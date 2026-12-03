//! The default microphone on macOS: Core Audio's voice-processing I/O unit
//! (`kAudioUnitSubType_VoiceProcessingIO`), Apple's echo cancellation, noise
//! suppression and automatic gain, as Chromium's own system echo
//! cancellation on macOS uses it. The unit hands 48 kHz mono float to
//! whoever listens, converting from the device itself, and needs both sides
//! running: with no call its output side plays silence.
//!
//! AVAudioEngine's voice processing was tried first: with the output chain
//! present the engine wouldn't start (error -10875), and without it the
//! input tap was never called.
//!
//! One unit, shared (VOICE-046): two voice-processing units in one app don't
//! work well together, so a voice prompt's recorder and a call hang off
//! this one. Its capture feeds both; its output side plays the call's mix.
//! It starts for the first of them and stops when the last lets go, so with
//! no call a voice prompt opens and releases the microphone as before
//! (VOICE-020, VOICE-023). During a call:
//!
//! - a voice prompt mutes the call's send (VOICE-047);
//! - muting the call mutes the unit, so it can say when you talk while
//!   muted (VOICE-057, macOS 14 and later), unless a voice prompt needs the
//!   microphone;
//! - when the default input or output changes (headphones, AirPods), the
//!   unit is opened again, and the call carries on (VOICE-058).

use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, TryLockError};
use std::thread;
use std::time::Duration;

use block2::RcBlock;
use objc2_audio_toolbox::{
    AURenderCallbackStruct, AUVoiceIOMutedSpeechActivityEventListener, AUVoiceIOOtherAudioDuckingConfiguration,
    AUVoiceIOOtherAudioDuckingLevel, AUVoiceIOSpeechActivityEvent, AudioComponentDescription, AudioComponentFindNext,
    AudioComponentInstanceDispose, AudioComponentInstanceNew, AudioOutputUnitStart, AudioOutputUnitStop, AudioUnit,
    AudioUnitGetProperty, AudioUnitInitialize, AudioUnitRender, AudioUnitRenderActionFlags, AudioUnitSetProperty,
    AudioUnitUninitialize, kAUVoiceIOProperty_MuteOutput, kAUVoiceIOProperty_MutedSpeechActivityEventListener,
    kAUVoiceIOProperty_OtherAudioDuckingConfiguration, kAUVoiceIOProperty_VoiceProcessingEnableAGC,
    kAudioOutputUnitProperty_CurrentDevice, kAudioOutputUnitProperty_EnableIO,
    kAudioOutputUnitProperty_SetInputCallback, kAudioUnitManufacturer_Apple, kAudioUnitProperty_SetRenderCallback,
    kAudioUnitProperty_StreamFormat, kAudioUnitScope_Global, kAudioUnitScope_Input, kAudioUnitScope_Output,
    kAudioUnitSubType_VoiceProcessingIO, kAudioUnitType_Output,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp, kAudioFormatFlagIsFloat,
    kAudioFormatFlagIsPacked, kAudioFormatLinearPCM,
};

use crate::call::{CallDevice, CallError, CallTap};
use crate::recorder::{OpenError, Sink, Source};
use crate::resample::RATE;

/// The unit's input element (the microphone) and output element (the speaker).
const INPUT: u32 = 1;
const OUTPUT: u32 = 0;
/// Frames the input callback's buffer holds before it has to grow.
const BUFFER_FRAMES: usize = 8192;
/// A device change comes as a burst of notifications (AirPods connecting
/// change the input, then the output, then the rate): the unit is opened
/// again once they've been quiet this long.
const SETTLE: Duration = Duration::from_millis(300);
/// Tries at opening it again, this far apart, before saying it's gone.
const REOPEN_TRIES: u32 = 5;
const REOPEN_WAIT: Duration = Duration::from_millis(500);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The unit and who's using it.
static HUB: LazyLock<Mutex<Hub>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct Hub {
    taps: Arc<Taps>,
    unit: Option<Unit>,
    /// Listening for default device changes, while there's a call.
    devices: Option<DeviceWatch>,
}

/// The call is muted: outside the hub, so muting never waits for it
/// (opening the unit again takes seconds).
static CALL_MUTED: AtomicBool = AtomicBool::new(false);

/// Who the unit's callbacks feed: shared with the callbacks and the
/// muted-speech listener, which never take the hub's lock (stopping the
/// unit waits for a callback in progress).
#[derive(Default)]
struct Taps(Mutex<Attached>);

#[derive(Default)]
struct Attached {
    /// Voice prompts recording, by id: the prompt bar and floating capture
    /// each have their own.
    recorders: Vec<(u64, Sink)>,
    call: Option<Arc<CallTap>>,
}

impl Taps {
    fn call(&self) -> Option<Arc<CallTap>> {
        lock(&self.0).call.clone()
    }
}

/// Ids for recorders on the unit.
static RECORDERS: AtomicU64 = AtomicU64::new(1);

impl Hub {
    fn has_recorder(&self) -> bool {
        !lock(&self.taps.0).recorders.is_empty()
    }

    fn has_call(&self) -> bool {
        lock(&self.taps.0).call.is_some()
    }

    fn start_unit(&mut self) -> Result<(), OpenError> {
        if self.unit.is_none() {
            self.unit = Some(Unit::start(&self.taps)?);
        }
        Ok(())
    }

    /// Stops the unit once no one is using it.
    fn stop_if_unused(&mut self) {
        if !self.has_recorder() && !self.has_call() {
            self.unit = None;
        }
    }

    /// The unit is muted only for a muted call with no voice prompt, and
    /// only where it can then say you're talking (VOICE-057).
    fn apply_mute(&mut self) {
        let mute = CALL_MUTED.load(Ordering::SeqCst) && self.has_call() && !self.has_recorder();
        if let Some(unit) = &mut self.unit
            && unit.hears_muted_speech()
        {
            unit.set_muted(mute);
        }
    }

    /// Opens the unit again on the devices that are the defaults now, for
    /// the call that's on. False when it couldn't.
    fn reopen(&mut self) -> bool {
        let Some(call) = self.taps.call() else {
            return true;
        };
        // The same unit started again on the new defaults, or failing
        // that, a new one.
        let restarted = self.unit.as_mut().is_some_and(Unit::restart);
        if !restarted {
            self.unit = None;
        }
        let opened = match self.start_unit() {
            Ok(()) => {
                let how = if restarted { "restarted" } else { "opened anew" };
                tracing::info!("[call] the default audio device changed; the voice unit {how}");
                let can_tell = self.unit.as_ref().is_some_and(Unit::hears_muted_speech);
                call.set_talking_while_muted(can_tell.then_some(false));
                self.apply_mute();
                call.set_device_error(None);
                true
            }
            Err(err) => {
                call.set_device_error(Some(err.to_string()));
                false
            }
        };
        #[cfg(test)]
        tests::REOPENED.fetch_add(1, Ordering::SeqCst);
        opened
    }
}

/// A voice prompt's recorder on the unit (VOICE-020).
struct Recorder {
    id: u64,
}

pub(super) fn open(sink: Sink) -> Result<Box<dyn Source>, OpenError> {
    let id = RECORDERS.fetch_add(1, Ordering::Relaxed);
    let mut hub = lock(&HUB);
    lock(&hub.taps.0).recorders.push((id, sink));
    if let Err(err) = hub.start_unit() {
        lock(&hub.taps.0).recorders.retain(|(other, _)| *other != id);
        return Err(err);
    }
    // A muted call's unit hears again, for the prompt.
    hub.apply_mute();
    if let Some(call) = hub.taps.call() {
        call.set_prompting(true);
    }
    Ok(Box::new(Recorder { id }))
}

impl Source for Recorder {
    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn stop(&mut self) {
        let mut hub = lock(&HUB);
        let (was_on, left) = {
            let mut attached = lock(&hub.taps.0);
            let before = attached.recorders.len();
            attached.recorders.retain(|(other, _)| *other != self.id);
            (before != attached.recorders.len(), attached.recorders.len())
        };
        if !was_on {
            return;
        }
        if left == 0
            && let Some(call) = hub.taps.call()
        {
            call.set_prompting(false);
        }
        hub.stop_if_unused();
        hub.apply_mute();
    }
}

/// The call on the unit (VOICE-046).
struct CallOnUnit {
    stopped: bool,
}

pub(super) fn open_call(tap: Arc<CallTap>) -> Result<Box<dyn CallDevice>, CallError> {
    let mut hub = lock(&HUB);
    if hub.has_call() {
        return Err(CallError::AlreadyInACall);
    }
    hub.start_unit()?;
    CALL_MUTED.store(true, Ordering::SeqCst);
    tap.set_prompting(hub.has_recorder());
    let can_tell = hub.unit.as_ref().is_some_and(Unit::hears_muted_speech);
    tap.set_talking_while_muted(can_tell.then_some(false));
    // From here the unit's callbacks feed it and play its mix.
    lock(&hub.taps.0).call = Some(tap);
    hub.apply_mute();
    hub.devices = DeviceWatch::start();
    Ok(Box::new(CallOnUnit { stopped: false }))
}

impl CallDevice for CallOnUnit {
    fn set_muted(&self, muted: bool) {
        CALL_MUTED.store(muted, Ordering::SeqCst);
        // The send is muted already (the call's own flag); the unit
        // follows, off this thread when the hub is busy.
        match HUB.try_lock() {
            Ok(mut hub) => hub.apply_mute(),
            Err(TryLockError::Poisoned(hub)) => hub.into_inner().apply_mute(),
            Err(TryLockError::WouldBlock) => {
                let _ = thread::Builder::new()
                    .name("nodus-call-mute".into())
                    .spawn(|| lock(&HUB).apply_mute());
            }
        }
    }

    fn stop(&mut self) {
        if std::mem::replace(&mut self.stopped, true) {
            return;
        }
        let devices = {
            let mut hub = lock(&HUB);
            lock(&hub.taps.0).call = None;
            CALL_MUTED.store(false, Ordering::SeqCst);
            hub.stop_if_unused();
            hub.apply_mute();
            hub.devices.take()
        };
        // Outside the hub's lock: its thread may be waiting for it.
        drop(devices);
    }
}

/// What the input callback needs.
struct Capture {
    unit: AudioUnit,
    taps: Arc<Taps>,
    buffer: Vec<f32>,
}

/// A started voice-processing unit; dropping it stops and disposes of it.
struct Unit {
    unit: AudioUnit,
    capture: *mut Capture,
    /// The output callback's: the taps, owned through `Arc::into_raw`.
    taps: *const Taps,
    /// Told when you talk while the unit is muted, where macOS can.
    muted_speech: Option<RcBlock<dyn Fn(AUVoiceIOSpeechActivityEvent)>>,
    muted: bool,
}

// SAFETY: the unit and its callback state are only started, changed,
// stopped and disposed of under the hub's lock; Core Audio's threads touch
// the callback state alone until the unit is disposed of.
unsafe impl Send for Unit {}

/// 48 kHz mono 32-bit float, packed.
fn format() -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: f64::from(RATE),
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
        mBytesPerPacket: 4,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4,
        mChannelsPerFrame: 1,
        mBitsPerChannel: 32,
        mReserved: 0,
    }
}

/// Sets a property from a value.
///
/// # Safety
///
/// `unit` must be a live audio unit and `T` the property's type.
unsafe fn set<T>(unit: AudioUnit, property: u32, scope: u32, element: u32, value: &T) -> Result<(), OpenError> {
    // SAFETY: the caller vouches for the unit and the type; the value lives across the call.
    let status = unsafe {
        AudioUnitSetProperty(
            unit,
            property,
            scope,
            element,
            std::ptr::from_ref(value).cast::<c_void>(),
            size_of::<T>() as u32,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(OpenError::NotReadable)
    }
}

impl Unit {
    fn start(taps: &Arc<Taps>) -> Result<Self, OpenError> {
        let desc = AudioComponentDescription {
            componentType: kAudioUnitType_Output,
            componentSubType: kAudioUnitSubType_VoiceProcessingIO,
            componentManufacturer: kAudioUnitManufacturer_Apple,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        // SAFETY: Core Audio calls on a unit this function creates; the
        // callback state is boxed (or reference counted) and outlives the
        // unit (freed in Drop after the unit is disposed of).
        unsafe {
            let component = AudioComponentFindNext(null_mut(), NonNull::from(&desc));
            if component.is_null() {
                return Err(OpenError::NotReadable);
            }
            let mut unit: AudioUnit = null_mut();
            if AudioComponentInstanceNew(component, NonNull::from(&mut unit)) != 0 || unit.is_null() {
                return Err(OpenError::NotReadable);
            }
            let capture = Box::into_raw(Box::new(Capture {
                unit,
                taps: Arc::clone(taps),
                buffer: vec![0.0; BUFFER_FRAMES],
            }));
            let mut this = Self {
                unit,
                capture,
                taps: Arc::into_raw(Arc::clone(taps)),
                muted_speech: None,
                muted: false,
            };
            let on: u32 = 1;
            set(
                unit,
                kAudioOutputUnitProperty_EnableIO,
                kAudioUnitScope_Input,
                INPUT,
                &on,
            )?;
            set(
                unit,
                kAudioUnitProperty_StreamFormat,
                kAudioUnitScope_Output,
                INPUT,
                &format(),
            )?;
            set(
                unit,
                kAudioUnitProperty_StreamFormat,
                kAudioUnitScope_Input,
                OUTPUT,
                &format(),
            )?;
            let input = AURenderCallbackStruct {
                inputProc: Some(on_input),
                inputProcRefCon: capture.cast(),
            };
            set(
                unit,
                kAudioOutputUnitProperty_SetInputCallback,
                kAudioUnitScope_Global,
                OUTPUT,
                &input,
            )?;
            let output = AURenderCallbackStruct {
                inputProc: Some(on_output),
                inputProcRefCon: this.taps.cast_mut().cast(),
            };
            set(
                unit,
                kAudioUnitProperty_SetRenderCallback,
                kAudioUnitScope_Input,
                OUTPUT,
                &output,
            )?;
            // Automatic gain, as getUserMedia's autoGainControl.
            set(
                unit,
                kAUVoiceIOProperty_VoiceProcessingEnableAGC,
                kAudioUnitScope_Global,
                INPUT,
                &on,
            )?;
            // Chromium doesn't duck other apps' audio; duck it as little as
            // macOS 14 and later allow (older systems refuse the property).
            let ducking = AUVoiceIOOtherAudioDuckingConfiguration {
                mEnableAdvancedDucking: 0,
                mDuckingLevel: AUVoiceIOOtherAudioDuckingLevel::Min,
            };
            let _ = set(
                unit,
                kAUVoiceIOProperty_OtherAudioDuckingConfiguration,
                kAudioUnitScope_Global,
                OUTPUT,
                &ducking,
            );
            // Talking while muted: macOS 14 and later; older systems refuse
            // the property, and the call can't tell.
            let listener_taps = Arc::clone(taps);
            let listener = RcBlock::new(move |event: AUVoiceIOSpeechActivityEvent| {
                if let Some(call) = listener_taps.call() {
                    call.set_talking_while_muted(Some(event == AUVoiceIOSpeechActivityEvent::HasStarted));
                }
            });
            let block: AUVoiceIOMutedSpeechActivityEventListener = RcBlock::as_ptr(&listener);
            if set(
                unit,
                kAUVoiceIOProperty_MutedSpeechActivityEventListener,
                kAudioUnitScope_Global,
                OUTPUT,
                &block,
            )
            .is_ok()
            {
                this.muted_speech = Some(listener);
            }
            if AudioUnitInitialize(unit) != 0 {
                return Err(OpenError::NotReadable);
            }
            if AudioOutputUnitStart(unit) != 0 {
                AudioUnitUninitialize(unit);
                return Err(OpenError::NotReadable);
            }
            Ok(this)
        }
    }

    /// Stops and starts the same unit again, on the devices that are the
    /// defaults now.
    /// A unit started afresh takes 2–4 s; this takes about 60 ms. False
    /// when the unit isn't on the defaults after all.
    fn restart(&mut self) -> bool {
        let (input, output) = (default_device(DEFAULT_DEVICES[0]), default_device(DEFAULT_DEVICES[1]));
        // SAFETY: a live unit this owns, and the properties' types; its
        // callback state outlives it.
        unsafe {
            AudioOutputUnitStop(self.unit);
            AudioUnitUninitialize(self.unit);
            self.muted = false;
            for (element, device) in [(INPUT, input), (OUTPUT, output)] {
                if let Some(device) = device {
                    let _ = set(
                        self.unit,
                        kAudioOutputUnitProperty_CurrentDevice,
                        kAudioUnitScope_Global,
                        element,
                        &device,
                    );
                }
            }
            if AudioUnitInitialize(self.unit) != 0 {
                return false;
            }
            if AudioOutputUnitStart(self.unit) != 0 {
                AudioUnitUninitialize(self.unit);
                return false;
            }
        }
        input.is_some() && output.is_some() && self.device(INPUT) == input && self.device(OUTPUT) == output
    }

    /// The device on the microphone's or the speaker's side.
    fn device(&self, element: u32) -> Option<u32> {
        let mut device = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: a live unit, and the property's type and size.
        let status = unsafe {
            AudioUnitGetProperty(
                self.unit,
                kAudioOutputUnitProperty_CurrentDevice,
                kAudioUnitScope_Global,
                element,
                NonNull::from(&mut device).cast(),
                NonNull::from(&mut size),
            )
        };
        (status == 0).then_some(device)
    }

    fn hears_muted_speech(&self) -> bool {
        self.muted_speech.is_some()
    }

    /// Mutes the microphone's side of the unit (`kAUVoiceIOProperty_MuteOutput`:
    /// the processed capture is the unit's "output").
    fn set_muted(&mut self, muted: bool) {
        if self.muted == muted {
            return;
        }
        let value = u32::from(muted);
        // SAFETY: a live unit, and the property's type.
        if unsafe {
            set(
                self.unit,
                kAUVoiceIOProperty_MuteOutput,
                kAudioUnitScope_Global,
                OUTPUT,
                &value,
            )
        }
        .is_ok()
        {
            self.muted = muted;
        } else {
            tracing::warn!("[call] the voice unit refused to be muted");
        }
    }
}

impl Drop for Unit {
    fn drop(&mut self) {
        // SAFETY: stops and disposes of the unit this owns; once disposed of,
        // no callback can run, so the callback state can be freed.
        unsafe {
            AudioOutputUnitStop(self.unit);
            AudioUnitUninitialize(self.unit);
            AudioComponentInstanceDispose(self.unit);
            drop(Box::from_raw(self.capture));
            drop(Arc::from_raw(self.taps));
        }
    }
}

/// The microphone has `frames` ready: render them into our buffer and pass
/// them to the recorder and the call.
unsafe extern "C-unwind" fn on_input(
    ref_con: NonNull<c_void>,
    flags: NonNull<AudioUnitRenderActionFlags>,
    time: NonNull<AudioTimeStamp>,
    bus: u32,
    frames: u32,
    _data: *mut AudioBufferList,
) -> i32 {
    // SAFETY: `ref_con` is the boxed `Capture` the unit was given, which
    // outlives it; Core Audio calls this on one thread at a time.
    let capture = unsafe { ref_con.cast::<Capture>().as_mut() };
    let count = frames as usize;
    if capture.buffer.len() < count {
        capture.buffer.resize(count, 0.0);
    }
    let mut list = AudioBufferList {
        mNumberBuffers: 1,
        mBuffers: [AudioBuffer {
            mNumberChannels: 1,
            mDataByteSize: frames * 4,
            mData: capture.buffer.as_mut_ptr().cast(),
        }],
    };
    // SAFETY: renders `frames` mono floats into a buffer that holds them.
    let status = unsafe {
        AudioUnitRender(
            capture.unit,
            flags.as_ptr(),
            time,
            bus,
            frames,
            NonNull::from(&mut list),
        )
    };
    if status == 0 {
        let samples = &capture.buffer[..count];
        let attached = lock(&capture.taps.0);
        for (_, sink) in &attached.recorders {
            sink.push(samples);
        }
        if let Some(call) = &attached.call {
            call.input(samples);
        }
    }
    status
}

/// The speaker side plays the call's mix, or nothing when there's no call.
unsafe extern "C-unwind" fn on_output(
    ref_con: NonNull<c_void>,
    flags: NonNull<AudioUnitRenderActionFlags>,
    _time: NonNull<AudioTimeStamp>,
    _bus: u32,
    _frames: u32,
    data: *mut AudioBufferList,
) -> i32 {
    // SAFETY: `ref_con` is the unit's own reference to the taps, released
    // only after the unit is disposed of.
    let call = unsafe { ref_con.cast::<Taps>().as_ref() }.call();
    // SAFETY: Core Audio hands a valid buffer list for the call; each
    // buffer's data holds `mDataByteSize` bytes of floats, as the format says.
    unsafe {
        if let Some(list) = data.as_mut() {
            let buffers = std::slice::from_raw_parts_mut(list.mBuffers.as_mut_ptr(), list.mNumberBuffers as usize);
            for buffer in buffers {
                if buffer.mData.is_null() {
                    continue;
                }
                match &call {
                    Some(call) => call.output(std::slice::from_raw_parts_mut(
                        buffer.mData.cast::<f32>(),
                        buffer.mDataByteSize as usize / 4,
                    )),
                    None => std::ptr::write_bytes(buffer.mData.cast::<u8>(), 0, buffer.mDataByteSize as usize),
                }
            }
        }
        if call.is_none() {
            let flags = flags.as_ptr();
            (*flags).0 |= AudioUnitRenderActionFlags::UnitRenderAction_OutputIsSilence.0;
        }
    }
    0
}

// The default devices and their changes, through the HAL.
#[repr(C)]
struct PropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

type PropertyListener = unsafe extern "C" fn(u32, u32, *const PropertyAddress, *mut c_void) -> i32;

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
    fn AudioObjectAddPropertyListener(
        object: u32,
        address: *const PropertyAddress,
        listener: PropertyListener,
        client: *mut c_void,
    ) -> i32;
    fn AudioObjectRemovePropertyListener(
        object: u32,
        address: *const PropertyAddress,
        listener: PropertyListener,
        client: *mut c_void,
    ) -> i32;
}

const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

/// `kAudioObjectSystemObject`.
const SYSTEM_OBJECT: u32 = 1;
/// `kAudioHardwarePropertyDefaultInputDevice`, `…DefaultOutputDevice`.
const DEFAULT_DEVICES: [u32; 2] = [fourcc(b"dIn "), fourcc(b"dOut")];
/// `kAudioObjectPropertyScopeGlobal`.
const GLOBAL: u32 = fourcc(b"glob");

/// The default input or output device (one of [`DEFAULT_DEVICES`]).
fn default_device(selector: u32) -> Option<u32> {
    let address = PropertyAddress {
        selector,
        scope: GLOBAL,
        element: 0,
    };
    let mut device = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: reads a device id into a u32 of the size given.
    let status = unsafe {
        AudioObjectGetPropertyData(
            SYSTEM_OBJECT,
            &address,
            0,
            std::ptr::null(),
            &mut size,
            (&raw mut device).cast(),
        )
    };
    (status == 0 && device != 0).then_some(device)
}

enum DeviceEvent {
    Changed,
    Stop,
}

/// The watch the HAL's listener reports to, by id: a call that ends lets go
/// of its watch after the hub's lock, so the next call's may already be up.
static DEVICE_EVENTS: Mutex<Option<(usize, mpsc::Sender<DeviceEvent>)>> = Mutex::new(None);
static WATCHES: AtomicUsize = AtomicUsize::new(1);

/// The HAL's listener: `client` is the watch's id.
unsafe extern "C" fn on_default_device(_: u32, _: u32, _: *const PropertyAddress, client: *mut c_void) -> i32 {
    if let Some((id, events)) = &*lock(&DEVICE_EVENTS)
        && *id == client.addr()
    {
        let _ = events.send(DeviceEvent::Changed);
    }
    0
}

/// Opens the unit again when the default input or output changes, while
/// there's a call (VOICE-058); dropping it stops listening.
struct DeviceWatch {
    id: usize,
    events: mpsc::Sender<DeviceEvent>,
    thread: Option<thread::JoinHandle<()>>,
}

impl DeviceWatch {
    fn start() -> Option<Self> {
        let id = WATCHES.fetch_add(1, Ordering::Relaxed);
        let (events, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("nodus-call-devices".into())
            .spawn(move || watch(&rx))
            .ok()?;
        *lock(&DEVICE_EVENTS) = Some((id, events.clone()));
        listen(id, true);
        Some(Self {
            id,
            events,
            thread: Some(thread),
        })
    }
}

/// Adds or removes the HAL listeners for watch `id`.
fn listen(id: usize, on: bool) {
    for selector in DEFAULT_DEVICES {
        let address = PropertyAddress {
            selector,
            scope: GLOBAL,
            element: 0,
        };
        let client = std::ptr::without_provenance_mut(id);
        // SAFETY: a static listener on the system object; its client data
        // is only an id, never dereferenced.
        let status = unsafe {
            if on {
                AudioObjectAddPropertyListener(SYSTEM_OBJECT, &address, on_default_device, client)
            } else {
                AudioObjectRemovePropertyListener(SYSTEM_OBJECT, &address, on_default_device, client)
            }
        };
        if on && status != 0 {
            tracing::warn!("[call] can't follow default device changes ({status})");
        }
    }
}

impl Drop for DeviceWatch {
    fn drop(&mut self) {
        listen(self.id, false);
        {
            let mut current = lock(&DEVICE_EVENTS);
            if current.as_ref().is_some_and(|(id, _)| *id == self.id) {
                *current = None;
            }
        }
        let _ = self.events.send(DeviceEvent::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Waits for a burst of changes to settle, then opens the unit again,
/// trying a few times while the new device comes up.
fn watch(events: &mpsc::Receiver<DeviceEvent>) {
    let mut tries = 0;
    loop {
        let event = if tries == 0 {
            events.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            events.recv_timeout(REOPEN_WAIT)
        };
        match event {
            Ok(DeviceEvent::Changed) => {
                loop {
                    match events.recv_timeout(SETTLE) {
                        Ok(DeviceEvent::Changed) => {}
                        Err(RecvTimeoutError::Timeout) => break,
                        Ok(DeviceEvent::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                tries = REOPEN_TRIES;
            }
            // The last try failed: again.
            Err(RecvTimeoutError::Timeout) => {}
            Ok(DeviceEvent::Stop) | Err(RecvTimeoutError::Disconnected) => return,
        }
        if lock(&HUB).reopen() {
            tries = 0;
        } else {
            tries -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::{Call, FRAME, FRAME_US, Frame, encoder, now_us};
    use crate::recorder::Recording;
    use std::process::Command;
    use std::time::Instant;

    /// A spoken sentence from `say`, as 48 kHz mono float (`afconvert`).
    fn spoken(dir: &str) -> Vec<f32> {
        let (aiff, wav) = (format!("{dir}/call-speech.aiff"), format!("{dir}/call-speech.wav"));
        let ok = Command::new("say")
            .args(["-v", "Samantha", "-o", &aiff])
            .arg("Testing the call. One, two, three. The quick brown fox jumps over the lazy dog.")
            .status()
            .is_ok_and(|s| s.success())
            && Command::new("afconvert")
                .args(["-f", "WAVE", "-d", "LEF32@48000", "-c", "1", &aiff, &wav])
                .status()
                .is_ok_and(|s| s.success());
        assert!(ok, "say and afconvert make the speech");
        let bytes = std::fs::read(wav).unwrap();
        let data = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
        bytes[data..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect()
    }

    /// Someone else saying `pcm` in slot 1: its frames come in as they're
    /// made, 20 ms apart, as the server forwards them.
    async fn hear_someone(call: &Call, pcm: &[f32], seq: &mut u32) {
        let mut encoder = encoder();
        let mut packet = vec![0u8; 1276];
        let frames = pcm.len() / FRAME;
        let start = tokio::time::Instant::now();
        for (i, chunk) in pcm.as_chunks::<FRAME>().0.iter().enumerate() {
            tokio::time::sleep_until(start + Duration::from_micros(i as u64 * FRAME_US)).await;
            let len = encoder.encode(chunk, FRAME, &mut packet).unwrap();
            call.hear(
                1,
                Frame {
                    seq: *seq,
                    start: i == 0,
                    end: i + 1 == frames,
                    sent_us: now_us(),
                    opus: packet[..len].to_vec(),
                },
            );
            *seq += 1;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }

    fn sent(frames: &mut tokio::sync::mpsc::Receiver<Frame>) -> usize {
        std::iter::from_fn(|| frames.try_recv().ok()).count()
    }

    fn watch_until(call: &Call, ok: impl Fn(&crate::call::CallStatus) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if ok(&call.status()) {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectSetPropertyData(
            object: u32,
            address: *const PropertyAddress,
            qualifier_size: u32,
            qualifier: *const c_void,
            size: u32,
            data: *const c_void,
        ) -> i32;
    }

    fn property(object: u32, selector: u32, scope: u32) -> Vec<u8> {
        let address = PropertyAddress {
            selector,
            scope,
            element: 0,
        };
        let mut data = vec![0u8; 4096];
        let mut size = data.len() as u32;
        // SAFETY: reads at most `size` bytes into a buffer that holds them.
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                std::ptr::null(),
                &mut size,
                data.as_mut_ptr().cast(),
            )
        };
        data.truncate(if status == 0 { size as usize } else { 0 });
        data
    }

    /// Another input device than the default, preferring a camera's.
    fn another_input() -> Option<(u32, String)> {
        let default = default_device(DEFAULT_DEVICES[0])?;
        let devices = property(SYSTEM_OBJECT, fourcc(b"dev#"), GLOBAL);
        let inputs: Vec<(u32, String)> = devices
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_ne_bytes(*b))
            .filter(|d| *d != default && !property(*d, fourcc(b"stm#"), fourcc(b"inpt")).is_empty())
            .map(|d| {
                let name = property(d, fourcc(b"name"), GLOBAL);
                let name = String::from_utf8_lossy(name.split(|b| *b == 0).next().unwrap_or_default()).into_owned();
                (d, name)
            })
            .collect();
        inputs
            .iter()
            .find(|(_, name)| name.contains("Cam"))
            .or_else(|| inputs.first())
            .cloned()
    }

    fn set_default_input(device: u32) {
        let address = PropertyAddress {
            selector: DEFAULT_DEVICES[0],
            scope: GLOBAL,
            element: 0,
        };
        // SAFETY: writes a device id, a u32, to the system object.
        let status = unsafe {
            AudioObjectSetPropertyData(
                SYSTEM_OBJECT,
                &address,
                0,
                std::ptr::null(),
                4,
                (&raw const device).cast(),
            )
        };
        assert_eq!(status, 0, "set the default input");
    }

    /// Puts the default input back, whatever happens.
    struct Restore(u32);

    impl Drop for Restore {
        fn drop(&mut self) {
            set_default_input(self.0);
        }
    }

    fn unit_input() -> Option<u32> {
        lock(&HUB).unit.as_ref().and_then(|u| u.device(INPUT))
    }

    /// How many times the device watch has opened the unit again.
    pub(super) static REOPENED: AtomicU64 = AtomicU64::new(0);

    /// Waits for the watch to open the unit again on `device`.
    fn wait_for_input(device: u32, reopened: u64) -> Option<Duration> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if REOPENED.load(Ordering::SeqCst) > reopened && unit_input() == Some(device) {
                return Some(start.elapsed());
            }
            thread::sleep(Duration::from_millis(10));
        }
        None
    }

    /// The call follows a change of the default input (VOICE-058), only when
    /// asked (`NODUS_CALL_SWITCH=<dir>`): it makes another input device the
    /// default for a few seconds (a camera's microphone if there is one),
    /// then puts the old one back.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "changes the default input device for a few seconds"]
    #[allow(clippy::print_stderr)] // A manual check says what it found.
    async fn follows_the_default_input() {
        use nodus_platform::permissions::{MediaAccess, microphone_access};
        let dir = std::env::var("NODUS_CALL_SWITCH").expect("NODUS_CALL_SWITCH names a scratch dir");
        if microphone_access() != MediaAccess::Granted {
            eprintln!("skipped: microphone access is {}", microphone_access().as_str());
            return;
        }
        let Some((other, name)) = another_input() else {
            eprintln!("skipped: no other input device");
            return;
        };
        let speech = spoken(&dir);
        let mut call = Call::start().unwrap();
        let _frames = call.take_frames();
        let original = default_device(DEFAULT_DEVICES[0]).unwrap();
        assert_eq!(unit_input(), Some(original));
        let mut seq = 0;
        let mut reopened;
        {
            let _restore = Restore(original);
            reopened = REOPENED.load(Ordering::SeqCst);
            set_default_input(other);
            let took = wait_for_input(other, reopened);
            eprintln!("default input → {name} ({other}): the unit was open again on it after {took:?}");
            assert!(took.is_some());
            // The device starting up.
            tokio::time::sleep(Duration::from_millis(500)).await;
            let played = call.stats(1).map_or(0, |s| s.played);
            hear_someone(&call, &speech, &mut seq).await;
            let played = call.stats(1).unwrap().played - played;
            eprintln!(
                "  then {played} of {} frames played; {:?}",
                speech.len() / FRAME,
                call.status()
            );
            assert_eq!(played as usize, speech.len() / FRAME);
            assert_eq!(call.status().device_error, None);
            reopened = REOPENED.load(Ordering::SeqCst);
        }
        let took = wait_for_input(original, reopened);
        eprintln!("default input back ({original}): the unit was open again on it after {took:?}");
        assert!(took.is_some());
        drop(call);
        assert!(lock(&HUB).unit.is_none());
    }

    /// A call on the real voice unit, only when asked (`NODUS_CALL_LIVE=<dir>`)
    /// and only when macOS already lets this process use the microphone, so
    /// it never prompts. Someone else's speech (`say`'s) comes in and plays
    /// out of the speakers, a voice prompt records during the call, and the
    /// unit is opened again as a default device change opens it. Speech
    /// played out of the speakers can't stand in for you talking: the voice
    /// unit takes everything the speakers play back out of the microphone,
    /// whichever app plays it, so what the call sends meanwhile is the echo
    /// it let through.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "uses the real microphone and speakers"]
    #[allow(clippy::print_stderr)] // A manual check says what it found.
    async fn a_call_on_the_real_voice_unit() {
        use nodus_platform::permissions::{MediaAccess, microphone_access};
        let dir = std::env::var("NODUS_CALL_LIVE").expect("NODUS_CALL_LIVE names a scratch dir");
        if microphone_access() != MediaAccess::Granted {
            eprintln!("skipped: microphone access is {}", microphone_access().as_str());
            return;
        }
        let speech = spoken(&dir);
        let mut call = Call::start().unwrap();
        let mut frames = call.take_frames().unwrap();
        let status = call.status();
        eprintln!("joined: {status:?}");
        assert!(status.muted && !status.prompting);
        assert!(matches!(Call::start(), Err(CallError::AlreadyInACall)));
        let mut seq = 0;

        // 1. Someone talks: it plays, their ring moves, and with the
        // microphone open (unmuted) the echo of it isn't sent back.
        call.set_muted(false);
        tokio::time::sleep(Duration::from_millis(1000)).await;
        sent(&mut frames);
        let rings = {
            let watch = call.watch();
            tokio::spawn(async move {
                let mut peak = 0.0f32;
                let mut watch = watch;
                while watch.changed().await.is_ok() {
                    let level = watch.borrow().others.iter().map(|(_, v)| *v).fold(0.0, f32::max);
                    peak = peak.max(level);
                }
                peak
            })
        };
        hear_someone(&call, &speech, &mut seq).await;
        let stats = call.stats(1).unwrap();
        let echo = sent(&mut frames);
        eprintln!(
            "1. heard {stats:?}; sent while it played (echo let through): {echo} of {} frames",
            speech.len() / FRAME
        );
        assert_eq!(stats.played as usize, speech.len() / FRAME);
        assert_eq!((stats.gaps, stats.late, stats.skipped), (0, 0, 0));
        assert!(
            echo * 10 < speech.len() / FRAME,
            "the voice unit cancels its own playback"
        );

        // 2. A voice prompt during the call: the call says so and sends
        // nothing; the prompt records the same capture.
        let recording = Recording::start().unwrap();
        assert!(watch_until(&call, |s| s.prompting));
        tokio::time::sleep(Duration::from_millis(2000)).await;
        let audio = recording.stop().await;
        assert!(watch_until(&call, |s| !s.prompting));
        let during = sent(&mut frames);
        std::fs::write(format!("{dir}/prompt-during-call.webm"), &audio.bytes).unwrap();
        eprintln!(
            "2. voice prompt: {} bytes in 2 s; {during} call frames sent meanwhile",
            audio.bytes.len()
        );
        assert_eq!(during, 0);
        assert!(audio.bytes.len() > 4000);

        // 3. Muted: the unit is muted too, when macOS can say you're talking.
        call.set_muted(true);
        let muted = lock(&HUB).unit.as_ref().is_some_and(|u| u.muted);
        eprintln!(
            "3. muted: the unit muted {muted}; talking while muted {:?}",
            call.status().talking_while_muted
        );
        assert_eq!(muted, call.status().talking_while_muted.is_some());
        // A voice prompt unmutes the unit while it records.
        let recording = Recording::start().unwrap();
        assert!(!lock(&HUB).unit.as_ref().is_some_and(|u| u.muted));
        recording.cancel();
        assert_eq!(lock(&HUB).unit.as_ref().is_some_and(|u| u.muted), muted);

        // 4. The unit opened again, as a default device change opens it:
        // the call carries on.
        let reopening = Instant::now();
        assert!(lock(&HUB).reopen());
        let took = reopening.elapsed();
        let before = call.stats(1).unwrap();
        hear_someone(&call, &speech, &mut seq).await;
        let stats = call.stats(1).unwrap();
        eprintln!(
            "4. reopened in {took:?}: {} frames played since, {} skipped while the new unit came up; {:?}",
            stats.played - before.played,
            stats.skipped - before.skipped,
            call.status()
        );
        // Once it's up, everything plays.
        let before = stats;
        hear_someone(&call, &speech, &mut seq).await;
        let stats = call.stats(1).unwrap();
        eprintln!(
            "   then: {} frames played, {} skipped",
            stats.played - before.played,
            stats.skipped - before.skipped
        );
        assert_eq!((stats.played - before.played) as usize, speech.len() / FRAME);
        assert_eq!(call.status().device_error, None);
        assert_eq!(lock(&HUB).unit.as_ref().is_some_and(|u| u.muted), muted);

        // Leaving lets go of the microphone.
        drop(call);
        let peak = rings.await.unwrap();
        eprintln!("their ring peaked at {peak}");
        assert!(peak > 0.3);
        assert!(lock(&HUB).unit.is_none());
        eprintln!("left: the voice unit is closed");
    }
}
