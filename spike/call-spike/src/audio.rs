//! Core Audio for the spike. The voice unit is the app's own
//! (crates/nodus-voice/src/capture/mac.rs: VoiceProcessingIO, 48 kHz mono
//! float, AGC on, other audio ducked as little as macOS allows), with one
//! change: its output side plays what the spike gives it instead of silence,
//! which is what gives Apple's echo cancellation something to cancel.
//!
//! The plain units (default output, HAL input) are the echo baseline.

use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};

use objc2_audio_toolbox::{
    AURenderCallbackStruct, AUVoiceIOOtherAudioDuckingConfiguration, AUVoiceIOOtherAudioDuckingLevel,
    AudioComponentDescription, AudioComponentFindNext, AudioComponentInstanceDispose, AudioComponentInstanceNew,
    AudioOutputUnitStart, AudioOutputUnitStop, AudioUnit, AudioUnitGetProperty, AudioUnitInitialize, AudioUnitRender,
    AudioUnitRenderActionFlags, AudioUnitSetProperty, AudioUnitUninitialize, kAUVoiceIOProperty_BypassVoiceProcessing,
    kAUVoiceIOProperty_OtherAudioDuckingConfiguration, kAUVoiceIOProperty_VoiceProcessingEnableAGC,
    kAudioOutputUnitProperty_CurrentDevice, kAudioOutputUnitProperty_EnableIO,
    kAudioOutputUnitProperty_SetInputCallback, kAudioUnitManufacturer_Apple, kAudioUnitProperty_Latency,
    kAudioUnitProperty_SetRenderCallback, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Global,
    kAudioUnitScope_Input, kAudioUnitScope_Output, kAudioUnitSubType_DefaultOutput, kAudioUnitSubType_HALOutput,
    kAudioUnitSubType_VoiceProcessingIO, kAudioUnitType_Output,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp, kAudioFormatFlagIsFloat,
    kAudioFormatFlagIsPacked, kAudioFormatLinearPCM,
};

pub const RATE: u32 = 48_000;
const INPUT: u32 = 1;
const OUTPUT: u32 = 0;

pub type OnInput = Box<dyn FnMut(&[f32]) + Send>;
pub type OnOutput = Box<dyn FnMut(&mut [f32]) + Send>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ducking {
    /// As the app sets it: advanced ducking off, level Min.
    Min,
    /// The unit's own default (no ducking property set).
    Default,
}

pub struct VoiceOpts {
    /// Pass the microphone through untouched (for timing the device path).
    pub bypass: bool,
    pub ducking: Ducking,
}

impl Default for VoiceOpts {
    fn default() -> Self {
        Self {
            bypass: false,
            ducking: Ducking::Min,
        }
    }
}

struct State {
    unit: AudioUnit,
    buffer: Vec<f32>,
    on_input: Option<OnInput>,
    on_output: Option<OnOutput>,
}

/// A started unit; dropping it stops and disposes of it.
pub struct Unit {
    unit: AudioUnit,
    state: *mut State,
}

// SAFETY: the unit is only stopped and disposed of from the owner's thread;
// the callback state is touched by Core Audio's threads alone until then.
unsafe impl Send for Unit {}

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

unsafe fn set<T>(unit: AudioUnit, property: u32, scope: u32, element: u32, value: &T) -> Result<(), String> {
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
        Err(format!("AudioUnitSetProperty {property}: {status}"))
    }
}

fn new_unit(sub_type: u32) -> Result<AudioUnit, String> {
    let desc = AudioComponentDescription {
        componentType: kAudioUnitType_Output,
        componentSubType: sub_type,
        componentManufacturer: kAudioUnitManufacturer_Apple,
        componentFlags: 0,
        componentFlagsMask: 0,
    };
    unsafe {
        let component = AudioComponentFindNext(null_mut(), NonNull::from(&desc));
        if component.is_null() {
            return Err("no such audio unit".into());
        }
        let mut unit: AudioUnit = null_mut();
        if AudioComponentInstanceNew(component, NonNull::from(&mut unit)) != 0 || unit.is_null() {
            return Err("AudioComponentInstanceNew failed".into());
        }
        Ok(unit)
    }
}

impl Unit {
    fn wrap(unit: AudioUnit, on_input: Option<OnInput>, on_output: Option<OnOutput>) -> Self {
        let state = Box::into_raw(Box::new(State {
            unit,
            buffer: vec![0.0; 8192],
            on_input,
            on_output,
        }));
        Self { unit, state }
    }

    fn input_callback(&self) -> AURenderCallbackStruct {
        AURenderCallbackStruct {
            inputProc: Some(on_input),
            inputProcRefCon: self.state.cast(),
        }
    }

    fn render_callback(&self) -> AURenderCallbackStruct {
        AURenderCallbackStruct {
            inputProc: Some(on_output),
            inputProcRefCon: self.state.cast(),
        }
    }

    fn start(&self) -> Result<(), String> {
        unsafe {
            let status = AudioUnitInitialize(self.unit);
            if status != 0 {
                return Err(format!("AudioUnitInitialize: {status}"));
            }
            let status = AudioOutputUnitStart(self.unit);
            if status != 0 {
                AudioUnitUninitialize(self.unit);
                return Err(format!("AudioOutputUnitStart: {status}"));
            }
        }
        Ok(())
    }

    /// The app's voice-processing unit, both sides live.
    pub fn voice(opts: &VoiceOpts, on_in: OnInput, on_out: OnOutput) -> Result<Self, String> {
        let unit = new_unit(kAudioUnitSubType_VoiceProcessingIO)?;
        let this = Self::wrap(unit, Some(on_in), Some(on_out));
        let on: u32 = 1;
        unsafe {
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
            set(
                unit,
                kAudioOutputUnitProperty_SetInputCallback,
                kAudioUnitScope_Global,
                OUTPUT,
                &this.input_callback(),
            )?;
            set(
                unit,
                kAudioUnitProperty_SetRenderCallback,
                kAudioUnitScope_Input,
                OUTPUT,
                &this.render_callback(),
            )?;
            set(
                unit,
                kAUVoiceIOProperty_VoiceProcessingEnableAGC,
                kAudioUnitScope_Global,
                INPUT,
                &on,
            )?;
            if opts.ducking == Ducking::Min {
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
            }
            if opts.bypass {
                set(
                    unit,
                    kAUVoiceIOProperty_BypassVoiceProcessing,
                    kAudioUnitScope_Global,
                    OUTPUT,
                    &on,
                )?;
            }
        }
        this.start()?;
        Ok(this)
    }

    /// The default output device, no processing.
    pub fn plain_output(on_out: OnOutput) -> Result<Self, String> {
        let unit = new_unit(kAudioUnitSubType_DefaultOutput)?;
        let this = Self::wrap(unit, None, Some(on_out));
        unsafe {
            set(
                unit,
                kAudioUnitProperty_StreamFormat,
                kAudioUnitScope_Input,
                OUTPUT,
                &format(),
            )?;
            set(
                unit,
                kAudioUnitProperty_SetRenderCallback,
                kAudioUnitScope_Input,
                OUTPUT,
                &this.render_callback(),
            )?;
        }
        this.start()?;
        Ok(this)
    }

    /// The default input device through a HAL unit, no processing.
    pub fn plain_input(on_in: OnInput) -> Result<Self, String> {
        let unit = new_unit(kAudioUnitSubType_HALOutput)?;
        let this = Self::wrap(unit, Some(on_in), None);
        let on: u32 = 1;
        let off: u32 = 0;
        let device = default_device(INPUT_SELECTOR)?;
        unsafe {
            set(
                unit,
                kAudioOutputUnitProperty_EnableIO,
                kAudioUnitScope_Input,
                INPUT,
                &on,
            )?;
            set(
                unit,
                kAudioOutputUnitProperty_EnableIO,
                kAudioUnitScope_Output,
                OUTPUT,
                &off,
            )?;
            set(
                unit,
                kAudioOutputUnitProperty_CurrentDevice,
                kAudioUnitScope_Global,
                OUTPUT,
                &device,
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
                kAudioOutputUnitProperty_SetInputCallback,
                kAudioUnitScope_Global,
                OUTPUT,
                &this.input_callback(),
            )?;
        }
        this.start()?;
        Ok(this)
    }

    /// The unit's own latency report (seconds), as Core Audio gives it.
    pub fn reported_latency(&self) -> f64 {
        let mut value: f64 = 0.0;
        let mut size = size_of::<f64>() as u32;
        unsafe {
            AudioUnitGetProperty(
                self.unit,
                kAudioUnitProperty_Latency,
                kAudioUnitScope_Global,
                0,
                NonNull::from(&mut value).cast(),
                NonNull::from(&mut size),
            );
        }
        value
    }
}

impl Drop for Unit {
    fn drop(&mut self) {
        unsafe {
            AudioOutputUnitStop(self.unit);
            AudioUnitUninitialize(self.unit);
            AudioComponentInstanceDispose(self.unit);
            drop(Box::from_raw(self.state));
        }
    }
}

unsafe extern "C-unwind" fn on_input(
    ref_con: NonNull<c_void>,
    flags: NonNull<AudioUnitRenderActionFlags>,
    time: NonNull<AudioTimeStamp>,
    bus: u32,
    frames: u32,
    _data: *mut AudioBufferList,
) -> i32 {
    let state = unsafe { ref_con.cast::<State>().as_mut() };
    let count = frames as usize;
    if state.buffer.len() < count {
        state.buffer.resize(count, 0.0);
    }
    let mut list = AudioBufferList {
        mNumberBuffers: 1,
        mBuffers: [AudioBuffer {
            mNumberChannels: 1,
            mDataByteSize: frames * 4,
            mData: state.buffer.as_mut_ptr().cast(),
        }],
    };
    let status = unsafe { AudioUnitRender(state.unit, flags.as_ptr(), time, bus, frames, NonNull::from(&mut list)) };
    if status == 0
        && let Some(on_input) = state.on_input.as_mut()
    {
        on_input(&state.buffer[..count]);
    }
    status
}

unsafe extern "C-unwind" fn on_output(
    ref_con: NonNull<c_void>,
    _flags: NonNull<AudioUnitRenderActionFlags>,
    _time: NonNull<AudioTimeStamp>,
    _bus: u32,
    _frames: u32,
    data: *mut AudioBufferList,
) -> i32 {
    let state = unsafe { ref_con.cast::<State>().as_mut() };
    unsafe {
        if let Some(list) = data.as_mut() {
            let buffers = std::slice::from_raw_parts_mut(list.mBuffers.as_mut_ptr(), list.mNumberBuffers as usize);
            for buffer in buffers {
                if buffer.mData.is_null() {
                    continue;
                }
                let samples =
                    std::slice::from_raw_parts_mut(buffer.mData.cast::<f32>(), buffer.mDataByteSize as usize / 4);
                match state.on_output.as_mut() {
                    Some(on_output) => on_output(samples),
                    None => samples.fill(0.0),
                }
            }
        }
    }
    0
}

// The few HAL calls the plain input needs.
#[repr(C)]
struct PropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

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
}

const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

const SYSTEM_OBJECT: u32 = 1;
const INPUT_SELECTOR: u32 = fourcc(b"dIn ");
const OUTPUT_SELECTOR: u32 = fourcc(b"dOut");
const GLOBAL: u32 = fourcc(b"glob");

fn default_device(selector: u32) -> Result<u32, String> {
    let address = PropertyAddress {
        selector,
        scope: GLOBAL,
        element: 0,
    };
    let mut device: u32 = 0;
    let mut size = 4u32;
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
    if status == 0 {
        Ok(device)
    } else {
        Err(format!("default device: {status}"))
    }
}

fn device_u32(device: u32, selector: u32, scope: u32) -> Option<u32> {
    let address = PropertyAddress {
        selector,
        scope,
        element: 0,
    };
    let mut value: u32 = 0;
    let mut size = 4u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            &address,
            0,
            std::ptr::null(),
            &mut size,
            (&raw mut value).cast(),
        )
    };
    (status == 0).then_some(value)
}

/// What the default devices report about their own latency, in frames:
/// (latency, safety offset, buffer size) for input then output.
pub fn device_report() -> String {
    let input_scope = fourcc(b"inpt");
    let output_scope = fourcc(b"outp");
    let latency = fourcc(b"ltnc");
    let safety = fourcc(b"saft");
    let buffer = fourcc(b"fsiz");
    let mut out = String::new();
    for (name, selector, scope) in [
        ("input", INPUT_SELECTOR, input_scope),
        ("output", OUTPUT_SELECTOR, output_scope),
    ] {
        let Ok(device) = default_device(selector) else { continue };
        out.push_str(&format!(
            "{name}: latency {:?} safety {:?} buffer {:?} frames; ",
            device_u32(device, latency, scope),
            device_u32(device, safety, scope),
            device_u32(device, buffer, GLOBAL),
        ));
    }
    out
}
