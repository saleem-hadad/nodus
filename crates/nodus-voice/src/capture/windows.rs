//! The default microphone and speaker on Windows: WASAPI shared mode in the
//! communications category, 48 kHz mono float, each on a thread of its own.
//!
//! A voice prompt's recorder opens a capture client of its own. A call
//! (VOICE-046) opens the default microphone and speaker together, on one
//! thread: the capture feeds the call, and the speaker plays its mix.
//!
//! The Mac shares one voice unit between a recorder and a call because two
//! voice-processing units in one app don't work well together. Windows
//! doesn't need that: its audio engine shares an endpoint between any
//! number of shared-mode clients, and each communications stream gets the
//! endpoint's voice processing. So a recorder and a call keep their own
//! clients, and what they share is the bookkeeping in [`USERS`]: one call at
//! a time, and the call knows when a voice prompt records (VOICE-047). The
//! rest of VOICE-046…VOICE-058 here:
//!
//! - echo cancellation's reference is the speaker the call plays on, where
//!   Windows lets the call say so (Windows 11), so what the call plays is
//!   taken back out of the microphone;
//! - Windows can't say when you talk while muted, so muting leaves the
//!   microphone open (the detector keeps its floor) and the call's own flag
//!   keeps it from sending; `talking_while_muted` stays `None` (VOICE-057);
//! - the call looks at the default devices twice a second, and opens them
//!   again when they change or one goes away (VOICE-058).

use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDCLNT_STREAMOPTIONS_NONE,
    AudioCategory_Communications, AudioClientProperties, EDataFlow, IAcousticEchoCancellationControl,
    IAudioCaptureClient, IAudioClient2, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0, eCapture, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::{SPEAKER_FRONT_CENTER, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, WaitForMultipleObjects,
    WaitForSingleObject,
};
use windows::core::{HSTRING, w};

use super::DeviceThread;
use crate::call::{CallDevice, CallError, CallTap};
use crate::recorder::{OpenError, Sink, Source};
use crate::resample::RATE;

/// The microphone's shared-mode buffer: 200 ms, in 100 ns units.
const BUFFER_DURATION: i64 = 2_000_000;
/// The speaker's: 40 ms, which is how far ahead the call's mix is played.
const PLAY_AHEAD: i64 = 400_000;
/// How long a device's thread waits for it before looking for a stop.
const WAIT_MS: u32 = 100;
/// How often a call looks at which devices are the defaults (VOICE-058).
const CHECK_DEFAULTS: Duration = Duration::from_millis(500);
/// Tries at opening a call's devices again, this far apart, before waiting
/// for the defaults to change.
const REOPEN_TRIES: u32 = 5;
const REOPEN_WAIT: Duration = Duration::from_millis(500);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Who's using the microphone: voice prompts recording, and the call.
static USERS: Mutex<Users> = Mutex::new(Users {
    recorders: 0,
    call: None,
});

struct Users {
    recorders: usize,
    call: Option<Arc<CallTap>>,
}

/// A voice prompt starts or stops recording: the call sends nothing while
/// any records (VOICE-047).
fn recording(on: bool) {
    let mut users = lock(&USERS);
    users.recorders = if on {
        users.recorders + 1
    } else {
        users.recorders.saturating_sub(1)
    };
    if let Some(call) = &users.call {
        call.set_prompting(users.recorders > 0);
    }
}

/// Runs `f` with COM set up for this thread; `f` lets go of everything COM
/// it made before returning.
fn with_com(f: impl FnOnce()) {
    // SAFETY: COM is set up for this thread and torn down after `f`.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    f();
    if com.is_ok() {
        // SAFETY: balances the CoInitializeEx that succeeded above.
        unsafe { CoUninitialize() };
    }
}

/// A voice prompt's recorder: the default microphone, on a client of its own.
struct Recorder {
    device: DeviceThread,
    recording: bool,
}

pub(super) fn open(sink: Sink) -> Result<Box<dyn Source>, OpenError> {
    // Before the device opens, so a call never sends the prompt's first words.
    recording(true);
    let device = DeviceThread::spawn("nodus-voice-mic", move |ready, stop| {
        with_com(|| {
            let opened = enumerator().and_then(|devices| Mic::open(&default(&devices, eCapture)?)?.start());
            match opened {
                Ok(mic) => {
                    let _ = ready.send(Ok(RATE));
                    mic.record(&sink, &stop);
                }
                Err(err) => {
                    let _ = ready.send(Err(err));
                }
            }
        });
    });
    match device {
        Ok(device) => Ok(Box::new(Recorder {
            device,
            recording: true,
        })),
        Err(err) => {
            recording(false);
            Err(err)
        }
    }
}

impl Source for Recorder {
    fn sample_rate(&self) -> u32 {
        self.device.sample_rate()
    }

    fn stop(&mut self) {
        self.device.stop();
        if std::mem::replace(&mut self.recording, false) {
            recording(false);
        }
    }
}

/// A call on the default microphone and speaker (VOICE-046).
struct CallOnDevices {
    device: DeviceThread,
    stopped: bool,
}

pub(super) fn open_call(tap: Arc<CallTap>) -> Result<Box<dyn CallDevice>, CallError> {
    {
        let mut users = lock(&USERS);
        if users.call.is_some() {
            return Err(CallError::AlreadyInACall);
        }
        tap.set_prompting(users.recorders > 0);
        users.call = Some(Arc::clone(&tap));
    }
    let device = DeviceThread::spawn("nodus-call-audio", move |ready, stop| {
        with_com(|| {
            let opened = enumerator().and_then(|devices| Duplex::open(&devices).map(|duplex| (devices, duplex)));
            match opened {
                Ok((devices, duplex)) => {
                    let _ = ready.send(Ok(RATE));
                    let _priority = AudioPriority::take();
                    carry(&devices, duplex, &tap, &stop);
                }
                Err(err) => {
                    let _ = ready.send(Err(err));
                }
            }
        });
    });
    match device {
        Ok(device) => Ok(Box::new(CallOnDevices { device, stopped: false })),
        Err(err) => {
            lock(&USERS).call = None;
            Err(err.into())
        }
    }
}

impl CallDevice for CallOnDevices {
    /// Windows can't say when you talk while muted, so the microphone stays
    /// open: the call's own flag keeps it from sending (VOICE-051).
    fn set_muted(&self, _muted: bool) {}

    fn stop(&mut self) {
        if std::mem::replace(&mut self.stopped, true) {
            return;
        }
        self.device.stop();
        lock(&USERS).call = None;
    }
}

/// The call's devices until it's over, opened again when the defaults
/// change or one goes away (VOICE-058). A failure puts the message in the
/// call's `device_error`, which clears once they're open again.
fn carry(devices: &IMMDeviceEnumerator, first: Duplex, tap: &CallTap, stop: &mpsc::Receiver<()>) {
    let mut open = Some(first);
    // Tries left at opening them again, and the defaults the last try was on.
    let mut tries = 0;
    let mut tried = Defaults::default();
    let mut check = Instant::now() + CHECK_DEFAULTS;
    loop {
        if let Some(duplex) = &open {
            if !matches!(stop.try_recv(), Err(TryRecvError::Empty)) {
                return;
            }
            if let Err(err) = duplex.serve(tap) {
                tracing::info!("[call] an audio device went away ({err}); opening the defaults again");
                open = None;
                tries = REOPEN_TRIES;
            }
        } else if !matches!(stop.recv_timeout(REOPEN_WAIT), Err(RecvTimeoutError::Timeout)) {
            return;
        }
        if Instant::now() >= check {
            check = Instant::now() + CHECK_DEFAULTS;
            let defaults = Defaults::now(devices);
            match &open {
                Some(duplex) if duplex.on != defaults => {
                    tracing::info!("[call] the default audio device changed; opening it");
                    open = None;
                    tries = REOPEN_TRIES;
                }
                None if tries == 0 && defaults != tried => tries = REOPEN_TRIES,
                _ => {}
            }
        }
        if open.is_none() && tries > 0 {
            tries -= 1;
            tried = Defaults::now(devices);
            match Duplex::open(devices) {
                Ok(duplex) => {
                    tracing::info!("[call] the audio devices are open again");
                    tap.set_device_error(None);
                    open = Some(duplex);
                    tries = 0;
                }
                Err(err) => tap.set_device_error(Some(err.to_string())),
            }
        }
    }
}

/// The call's thread as Windows' audio threads run (MMCSS's "Pro Audio",
/// as Chromium's are), so the speaker isn't starved; back to normal when
/// dropped.
struct AudioPriority(Option<HANDLE>);

impl AudioPriority {
    fn take() -> Self {
        let mut task = 0;
        // SAFETY: registers this thread with MMCSS; reverted on drop, on it.
        Self(unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &raw mut task) }.ok())
    }
}

impl Drop for AudioPriority {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            // SAFETY: the handle MMCSS gave this thread above.
            let _ = unsafe { AvRevertMmThreadCharacteristics(handle) };
        }
    }
}

/// The ids of the default microphone and speaker, which name them across opens.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Defaults([Option<String>; 2]);

impl Defaults {
    fn now(devices: &IMMDeviceEnumerator) -> Self {
        Self([eCapture, eRender].map(|flow| default(devices, flow).ok().and_then(|device| id(&device))))
    }
}

/// An endpoint's id.
fn id(device: &IMMDevice) -> Option<String> {
    // SAFETY: GetId hands over a string this frees with CoTaskMemFree, once.
    unsafe {
        let id = device.GetId().ok()?;
        let text = id.to_string().ok();
        CoTaskMemFree(Some(id.as_ptr().cast_const().cast()));
        text
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator, OpenError> {
    // SAFETY: COM is set up on this thread (`with_com`).
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(|_| OpenError::NotReadable)
}

/// The default microphone (`eCapture`) or speaker (`eRender`).
fn default(devices: &IMMDeviceEnumerator, flow: EDataFlow) -> Result<IMMDevice, OpenError> {
    // SAFETY: a call on a live enumerator.
    unsafe { devices.GetDefaultAudioEndpoint(flow, eConsole) }.map_err(|_| OpenError::NotFound)
}

fn opened(err: &windows::core::Error) -> OpenError {
    if err.code() == E_ACCESSDENIED {
        OpenError::NotAllowed
    } else {
        OpenError::NotReadable
    }
}

/// An auto-reset event WASAPI signals; closed when dropped.
struct Event(HANDLE);

impl Event {
    fn new() -> Result<Self, OpenError> {
        // SAFETY: a new unnamed auto-reset event, owned from here.
        unsafe { CreateEventW(None, false, false, None) }
            .map(Self)
            .map_err(|_| OpenError::NotReadable)
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: closes the event this owns, once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// A shared-mode client on `device` in the communications category, which
/// brings the endpoint's voice processing; 48 kHz mono float (Windows
/// converts), signalling `event` when there's data or room; not started.
fn client(device: &IMMDevice, buffer: i64, event: &Event) -> Result<IAudioClient2, OpenError> {
    // SAFETY: WASAPI calls on this thread's COM objects, with a format and
    // properties that live across the calls that read them.
    unsafe {
        let client: IAudioClient2 = device.Activate(CLSCTX_ALL, None).map_err(|e| opened(&e))?;
        let properties = AudioClientProperties {
            cbSize: size_of::<AudioClientProperties>() as u32,
            bIsOffload: false.into(),
            eCategory: AudioCategory_Communications,
            Options: AUDCLNT_STREAMOPTIONS_NONE,
        };
        client.SetClientProperties(&properties).map_err(|e| opened(&e))?;
        let format = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                nChannels: 1,
                nSamplesPerSec: RATE,
                nAvgBytesPerSec: RATE * 4,
                nBlockAlign: 4,
                wBitsPerSample: 32,
                cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: 32,
            },
            dwChannelMask: SPEAKER_FRONT_CENTER,
            SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
        };
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                buffer,
                0,
                (&raw const format).cast::<WAVEFORMATEX>(),
                None,
            )
            .map_err(|e| opened(&e))?;
        client.SetEventHandle(event.0).map_err(|e| opened(&e))?;
        Ok(client)
    }
}

/// A capture client; stopped when dropped.
struct Mic {
    client: IAudioClient2,
    capture: IAudioCaptureClient,
    event: Event,
}

impl Mic {
    /// Sets one up on `device`, not started yet.
    fn open(device: &IMMDevice) -> Result<Self, OpenError> {
        let event = Event::new()?;
        let client = client(device, BUFFER_DURATION, &event)?;
        // SAFETY: a call on the initialized client.
        let capture = unsafe { client.GetService::<IAudioCaptureClient>() }.map_err(|e| opened(&e))?;
        Ok(Self { client, capture, event })
    }

    fn start(self) -> Result<Self, OpenError> {
        // SAFETY: a call on the initialized client.
        unsafe { self.client.Start() }.map_err(|e| opened(&e))?;
        Ok(self)
    }

    /// Echo cancellation takes what the endpoint `speaker` plays back out,
    /// where Windows lets a client say which (Windows 11); elsewhere the
    /// endpoint's processing picks.
    fn cancel_echo_of(&self, speaker: &str) {
        // SAFETY: calls on the initialized client, with an id that lives
        // across the call that reads it.
        unsafe {
            if let Ok(control) = self.client.GetService::<IAcousticEchoCancellationControl>()
                && let Err(err) = control.SetEchoCancellationRenderEndpoint(&HSTRING::from(speaker))
            {
                tracing::warn!("[call] echo cancellation won't follow the speaker ({err})");
            }
        }
    }

    /// Hands each packet to `sink` until told to stop.
    fn record(&self, sink: &Sink, stop: &mpsc::Receiver<()>) {
        loop {
            if !matches!(stop.try_recv(), Err(TryRecvError::Empty)) {
                return;
            }
            // SAFETY: the event belongs to this client and is open.
            let woke = unsafe { WaitForSingleObject(self.event.0, WAIT_MS) };
            if woke != WAIT_OBJECT_0 {
                continue;
            }
            if self.drain(|samples| sink.push(samples)).is_err() {
                // The device went away: stop feeding, wait to be stopped.
                let _ = stop.recv();
                return;
            }
        }
    }

    /// Hands every packet waiting to `push`.
    fn drain(&self, mut push: impl FnMut(&[f32])) -> windows::core::Result<()> {
        // SAFETY: GetBuffer's pointer is valid for `frames` mono f32 samples
        // until the matching ReleaseBuffer.
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let mut data = std::ptr::null_mut();
                let mut frames = 0;
                let mut flags = 0;
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let count = frames as usize;
                if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                    push(&vec![0.0; count]);
                } else {
                    push(std::slice::from_raw_parts(data.cast::<f32>(), count));
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        // SAFETY: stops this client's stream; its event closes after.
        let _ = unsafe { self.client.Stop() };
    }
}

/// A render client playing a call's mix; stopped when dropped.
struct Speaker {
    client: IAudioClient2,
    render: IAudioRenderClient,
    event: Event,
    /// Its buffer, in frames.
    frames: u32,
}

impl Speaker {
    /// Starts one on `device`, its buffer full of silence.
    fn open(device: &IMMDevice) -> Result<Self, OpenError> {
        let event = Event::new()?;
        let client = client(device, PLAY_AHEAD, &event)?;
        // SAFETY: calls on the initialized client; the buffer it hands is
        // released straight back, as silence.
        unsafe {
            let render = client.GetService::<IAudioRenderClient>().map_err(|e| opened(&e))?;
            let frames = client.GetBufferSize().map_err(|e| opened(&e))?;
            let speaker = Self {
                client,
                render,
                event,
                frames,
            };
            speaker
                .render
                .GetBuffer(frames)
                .and_then(|_| {
                    speaker
                        .render
                        .ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
                })
                .and_then(|()| speaker.client.Start())
                .map_err(|e| opened(&e))?;
            Ok(speaker)
        }
    }

    /// Fills the room in its buffer with the call's mix.
    fn play(&self, tap: &CallTap) -> windows::core::Result<()> {
        // SAFETY: GetBuffer's pointer is valid for `room` mono f32 samples
        // until the matching ReleaseBuffer.
        unsafe {
            let room = self.frames.saturating_sub(self.client.GetCurrentPadding()?);
            if room == 0 {
                return Ok(());
            }
            let data = self.render.GetBuffer(room)?;
            tap.output(std::slice::from_raw_parts_mut(data.cast::<f32>(), room as usize));
            self.render.ReleaseBuffer(room, 0)
        }
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        // SAFETY: stops this client's stream; its event closes after.
        let _ = unsafe { self.client.Stop() };
    }
}

/// A call's microphone and speaker, on the defaults it opened.
struct Duplex {
    mic: Mic,
    speaker: Speaker,
    on: Defaults,
}

impl Duplex {
    fn open(devices: &IMMDeviceEnumerator) -> Result<Self, OpenError> {
        let (mic, speaker) = (default(devices, eCapture)?, default(devices, eRender)?);
        let on = Defaults([id(&mic), id(&speaker)]);
        let speaker = Speaker::open(&speaker)?;
        let mic = Mic::open(&mic)?;
        if let Some(id) = &on.0[1] {
            mic.cancel_echo_of(id);
        }
        Ok(Self {
            mic: mic.start()?,
            speaker,
            on,
        })
    }

    /// Waits for either side, then hands the capture to the call and its mix
    /// to the speaker. An error means a device went away.
    fn serve(&self, tap: &CallTap) -> windows::core::Result<()> {
        // SAFETY: both events belong to these clients and are open.
        unsafe { WaitForMultipleObjects(&[self.mic.event.0, self.speaker.event.0], false, WAIT_MS) };
        self.mic.drain(|samples| tap.input(samples))?;
        self.speaker.play(tap)
    }
}
