//! The default microphone, with the OS's voice processing standing in for
//! the echo cancellation, noise suppression and automatic gain Chromium's
//! `getUserMedia` constraints turn on (VOICE-020):
//!
//! - macOS: Core Audio's voice-processing unit (Apple's echo cancellation,
//!   noise suppression and AGC), other audio ducked as little as macOS
//!   allows; one unit, which a call shares (VOICE-046);
//! - Windows: WASAPI shared-mode capture of the default endpoint in the
//!   communications category, so the endpoint's communications processing
//!   (echo cancellation, noise suppression, AGC where the device or Windows
//!   provides them) is applied, converted by Windows to 48 kHz mono float.
//!
//! A call (VOICE-046) has the microphone and the speaker: on the Mac it
//! shares the voice unit with dictation; on Windows it opens WASAPI clients
//! of its own on the default microphone and speaker, in the communications
//! category too.
//!
//! On Windows each device runs on a thread of its own that owns it, so a
//! [`Source`] can be stopped from anywhere; on the Mac the shared unit is
//! started by whoever needs it first and stopped when the last lets go.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;

use std::sync::Arc;

use crate::call::{CallDevice, CallError, CallTap};
use crate::recorder::{OpenError, Sink, Source};

/// Opens the default microphone, feeding `sink`.
pub fn open_default(sink: Sink) -> Result<Box<dyn Source>, OpenError> {
    #[cfg(target_os = "macos")]
    {
        mac::open(sink)
    }
    #[cfg(windows)]
    {
        windows::open(sink)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        drop(sink);
        Err(OpenError::NotFound)
    }
}

/// Joins a call to the default microphone and speaker (VOICE-046): the
/// voice unit on the Mac, WASAPI on Windows; elsewhere there are no calls.
pub(crate) fn open_call(tap: Arc<CallTap>) -> Result<Box<dyn CallDevice>, CallError> {
    #[cfg(target_os = "macos")]
    {
        mac::open_call(tap)
    }
    #[cfg(windows)]
    {
        windows::open_call(tap)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        drop(tap);
        Err(CallError::NotOnThisPlatform)
    }
}

/// A device thread's handle: tells it to stop and waits for it.
#[cfg(windows)]
pub(crate) struct DeviceThread {
    rate: u32,
    stop: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl DeviceThread {
    /// Runs `run` on its own thread: it opens the device, reports the rate
    /// (or why it couldn't) through `ready`, captures until told to stop,
    /// then closes the device.
    pub(crate) fn spawn(
        name: &str,
        run: impl FnOnce(std::sync::mpsc::SyncSender<Result<u32, OpenError>>, std::sync::mpsc::Receiver<()>)
        + Send
        + 'static,
    ) -> Result<Self, OpenError> {
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || run(ready_tx, stop_rx))
            .map_err(|_| OpenError::NotReadable)?;
        match ready_rx.recv() {
            Ok(Ok(rate)) => Ok(Self {
                rate,
                stop: Some(stop_tx),
                thread: Some(thread),
            }),
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(_) => {
                let _ = thread.join();
                Err(OpenError::NotReadable)
            }
        }
    }
}

#[cfg(windows)]
impl Source for DeviceThread {
    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn stop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
