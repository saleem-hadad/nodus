import AVFoundation
import NodusKit

/// Where a call's sound comes from and goes to (27 MOB-244): the phone's
/// own audio, or a debug build's stand-in. It hands the call what the
/// microphone hears and plays what the call gives, until it's stopped.
@MainActor
protocol CallDevice: AnyObject {
    /// The microphone may be used, asking the first time (MOB-252).
    func allowed() async -> Bool
    /// Starts hearing and playing `call`; without the `microphone`, it
    /// only plays.
    func start(_ call: PhoneCall, microphone: Bool) throws
    func stop()
}

/// The phone's audio (MOB-244): the session in `.playAndRecord` with mode
/// `.voiceChat`, and `AVAudioEngine` with voice processing on, which is the
/// voice-processing unit: its echo cancelling takes what the call plays
/// back out of the microphone. The microphone goes to the call as the unit
/// hands it over, and the call's mix plays through a source node at 48 kHz.
///
/// It plays from the speaker, or headphones when they're on (MOB-251), and
/// goes on with the phone locked (the `audio` background mode, MOB-250). A
/// phone call or Siri pauses it, and it comes back when they end, still in
/// the call (MOB-249).
@MainActor
final class EngineDevice: CallDevice {
    private let engine = AVAudioEngine()
    private var observers: [any NSObjectProtocol] = []

    func allowed() async -> Bool {
        switch AVAudioApplication.shared.recordPermission {
        case .granted: true
        case .denied: false
        default: await AVAudioApplication.requestRecordPermission()
        }
    }

    func start(_ call: PhoneCall, microphone: Bool) throws {
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(
            .playAndRecord, mode: .voiceChat, options: [.defaultToSpeaker, .allowBluetoothHFP, .allowBluetoothA2DP])
        // 10 ms at a time, so the call hears the microphone soon.
        try? session.setPreferredIOBufferDuration(0.01)
        try session.setActive(true)
        if microphone {
            let input = engine.inputNode
            try input.setVoiceProcessingEnabled(true)
            let format = input.outputFormat(forBus: 0)
            let sink = AVAudioSinkNode(receiverBlock: Self.hearing(call, rate: format.sampleRate))
            engine.attach(sink)
            engine.connect(input, to: sink, format: format)
        }
        let mono = AVAudioFormat(standardFormatWithSampleRate: PhoneCall.rate, channels: 1)!
        let source = AVAudioSourceNode(format: mono, renderBlock: Self.playing(call))
        engine.attach(source)
        engine.connect(source, to: engine.mainMixerNode, format: mono)
        engine.prepare()
        try engine.start()
        let center = NotificationCenter.default
        observers = [
            center.addObserver(forName: AVAudioSession.interruptionNotification, object: session, queue: .main) {
                [weak self] note in
                let began = (note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt)
                    == AVAudioSession.InterruptionType.began.rawValue
                MainActor.assumeIsolated { self?.interrupted(began: began) }
            },
            // A route that changes (headphones in or out) stops the engine.
            center.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main) {
                [weak self] _ in
                MainActor.assumeIsolated { self?.again() }
            },
        ]
    }

    func stop() {
        for observer in observers {
            NotificationCenter.default.removeObserver(observer)
        }
        observers = []
        engine.stop()
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    /// MOB-249: paused while a phone call or Siri has the audio, and back
    /// once they let it go.
    private func interrupted(began: Bool) {
        if began {
            engine.pause()
        } else {
            again()
        }
    }

    private func again() {
        try? AVAudioSession.sharedInstance().setActive(true)
        if !engine.isRunning {
            try? engine.start()
        }
    }

    /// What the voice-processing unit hears, to the call: its first channel,
    /// at its own rate. Made outside the main actor, as it runs on the
    /// audio's own thread.
    nonisolated private static func hearing(_ call: PhoneCall, rate: Double) -> AVAudioSinkNodeReceiverBlock {
        { _, frames, list in
            let buffers = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: list))
            guard let first = buffers.first, let data = first.mData else { return noErr }
            let samples = UnsafeBufferPointer(start: data.assumingMemoryBound(to: Float.self), count: Int(frames))
            call.input(Array(samples), rate: rate)
            return noErr
        }
    }

    /// The call's mix, to the speaker.
    nonisolated private static func playing(_ call: PhoneCall) -> AVAudioSourceNodeRenderBlock {
        { _, _, frames, list in
            let mix = call.output(Int(frames))
            for buffer in UnsafeMutableAudioBufferListPointer(list) {
                guard let data = buffer.mData?.assumingMemoryBound(to: Float.self) else { continue }
                mix.withUnsafeBufferPointer { samples in
                    data.update(from: samples.baseAddress!, count: min(samples.count, Int(frames)))
                }
            }
            return noErr
        }
    }
}

/// A debug build's stand-in for the phone's audio (`-NodusCannedCall`), for
/// UI tests and simulators: a voice saying syllables over a quiet room, 20
/// ms at a time, as the call's voice detection hears speech, so the call
/// sends while it's unmuted; and the call's mix taken as a speaker takes
/// it. `denied` stands for a microphone that isn't allowed (MOB-252).
@MainActor
final class CannedDevice: CallDevice {
    private let allowedToRecord: Bool
    private var running: Task<Void, Never>?

    init(allowed: Bool) {
        allowedToRecord = allowed
    }

    func allowed() async -> Bool {
        allowedToRecord
    }

    func start(_ call: PhoneCall, microphone: Bool) throws {
        running = Task.detached {
            var at = 0
            let frame = Int(PhoneCall.rate) / 50
            while !Task.isCancelled {
                if microphone {
                    call.input(CannedVoice.samples(from: at, count: frame), rate: PhoneCall.rate)
                }
                _ = call.output(frame)
                at += frame
                try? await Task.sleep(for: .milliseconds(20))
            }
        }
    }

    func stop() {
        running?.cancel()
        running = nil
    }
}

/// The stand-in's voice: syllables of 180 ms with 70 ms between them, a
/// voice's pitch with its harmonics, at most −22 dBFS, over room noise, at
/// 48 kHz. As nodus-server's call tests make it.
enum CannedVoice {
    static func samples(from: Int, count: Int) -> [Float] {
        let gain = Float(pow(10, -22.0 / 20.0)) / 0.883
        var seed = UInt32(99) ^ UInt32(truncatingIfNeeded: from)
        return (from..<from + count).map { i in
            let t = Float(i) / 48_000
            let syllable = t.truncatingRemainder(dividingBy: 0.25)
            let envelope = syllable < 0.18 ? sin(.pi * syllable / 0.18) : 0
            let phase = 2 * .pi * (130 * t - 12 / (2 * .pi * 3) * cos(2 * .pi * 3 * t))
            var voiced: Float = 0
            for harmonic in 1..<12 {
                voiced += sin(phase * Float(harmonic)) / Float(harmonic)
            }
            seed ^= seed << 13
            seed ^= seed >> 17
            seed ^= seed << 5
            let noise = (Float(seed) / Float(UInt32.max) * 2 - 1) * 0.005
            return gain * envelope * voiced + noise
        }
    }
}
