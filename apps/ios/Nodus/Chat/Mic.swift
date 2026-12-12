import AVFoundation
import NodusKit
import Observation
import SwiftUI

/// The composer's mic (27 MOB-129, MOB-130): a tap records AAC in an m4a,
/// a tap again sends it to the paired Mac's `voice:transcribe` (MOB-038),
/// whichever machine the session is on, and the words go into the field at
/// the caret (CHAT-030). Servers don't transcribe: they have no key.
@MainActor @Observable
final class MicModel {
    enum Phase: Equatable {
        case idle, recording, transcribing
    }

    /// Why the mic couldn't, until it's tapped again.
    struct Problem: Equatable {
        let text: String
        /// Settings is where it's put right: the microphone isn't allowed.
        var settings = false
    }

    private(set) var phase = Phase.idle
    /// How loud it is while it records, 0…1.
    private(set) var level = 0.0
    private(set) var problem: Problem?

    @ObservationIgnored private var recorder: (any Recorder)?
    @ObservationIgnored private var metering: Task<Void, Never>?
    @ObservationIgnored private let canned: DevFlags.CannedMic?

    /// MOB-130's words.
    static let noMac = "Voice goes through your Mac, and it can’t be reached."
    static let notAllowed = "Allow the microphone for Nodus in Settings."

    init(canned: DevFlags.CannedMic? = DevFlags.cannedMic(arguments: ProcessInfo.processInfo.arguments)) {
        self.canned = canned
    }

    /// A tap: it starts recording, or stops and puts the words in with
    /// `put`. `mac` is the Mac that transcribes, if one can be reached, and
    /// `projectId` the session's project when it's that Mac's, whose names
    /// hint the words (VOICE-012).
    func tap(mac: MachineModel?, projectId: String?, put: @escaping (String) -> Void) async {
        switch phase {
        case .idle: await start(mac: mac)
        case .recording: await finish(mac: mac, projectId: projectId, put: put)
        case .transcribing: break
        }
    }

    /// Stops recording, and nothing is sent: Esc, or the chat went.
    func cancel() {
        guard phase == .recording else { return }
        stopMetering()
        recorder?.cancel()
        recorder = nil
        phase = .idle
    }

    private func start(mac: MachineModel?) async {
        problem = nil
        guard mac != nil else {
            problem = Problem(text: Self.noMac)
            return
        }
        let recorder: any Recorder = canned.map { CannedRecorder(allowed: $0 != .denied) } ?? MicRecorder()
        guard await recorder.allowed() else {
            problem = Problem(text: Self.notAllowed, settings: true)
            return
        }
        do {
            try recorder.start()
        } catch {
            problem = Problem(text: "The microphone didn’t start: \(error.localizedDescription)")
            return
        }
        self.recorder = recorder
        phase = .recording
        // MOB-248: the call sends nothing while a prompt records.
        Calls.app.prompting(true)
        metering = Task { [weak self] in
            while !Task.isCancelled {
                self?.level = recorder.level()
                try? await Task.sleep(for: .milliseconds(60))
            }
        }
    }

    private func finish(mac: MachineModel?, projectId: String?, put: (String) -> Void) async {
        stopMetering()
        guard let recorder else {
            phase = .idle
            return
        }
        self.recorder = nil
        let audio: Data
        do {
            audio = try recorder.stop()
        } catch {
            problem = Problem(text: "The recording couldn’t be read: \(error.localizedDescription)")
            phase = .idle
            return
        }
        guard let mac else {
            problem = Problem(text: Self.noMac)
            phase = .idle
            return
        }
        phase = .transcribing
        do {
            switch try await mac.transcribe(audio, projectId: projectId) {
            case .text(let words):
                put(words)
            case .failed(let error, _):
                problem = Problem(text: error)
            }
        } catch {
            problem = Problem(text: MachineModel.why(error))
        }
        phase = .idle
    }

    private func stopMetering() {
        metering?.cancel()
        metering = nil
        level = 0
        Calls.app.prompting(false)
    }
}

/// Words put into the field at the caret (CHAT-030), or in place of what's
/// selected, with a space between them and the words either side where
/// there's none.
enum Spoken {
    /// `text` with `words` in it at `range` (the end when there's none),
    /// and where the caret goes, after the words, in characters from the
    /// start.
    static func insert(_ words: String, into text: String, at range: Range<String.Index>?) -> (text: String, caret: Int)
    {
        var range = range ?? text.endIndex..<text.endIndex
        if range.upperBound > text.endIndex {
            range = text.endIndex..<text.endIndex
        }
        let words = words.trimmingCharacters(in: .whitespacesAndNewlines)
        let before = text[..<range.lowerBound]
        let after = text[range.upperBound...]
        guard !words.isEmpty else {
            return (text, before.count)
        }
        let lead = before.last.map { !$0.isWhitespace } == true ? " " : ""
        let trail = after.first.map { !$0.isWhitespace && !$0.isPunctuation } == true ? " " : ""
        return (String(before) + lead + words + trail + String(after), before.count + lead.count + words.count)
    }
}

/// Records what's said, as an m4a.
@MainActor
protocol Recorder: AnyObject {
    /// The microphone may be used, asking the first time.
    func allowed() async -> Bool
    func start() throws
    /// How loud it is now, 0…1.
    func level() -> Double
    /// Stops, and gives the recording.
    func stop() throws -> Data
    /// Stops, and throws the recording away.
    func cancel()
}

/// The microphone: AAC, mono, 16 kHz, in an m4a.
@MainActor
final class MicRecorder: Recorder {
    private var recorder: AVAudioRecorder?
    private let file = FileManager.default.temporaryDirectory.appending(path: "nodus-prompt-\(UUID().uuidString).m4a")
    /// It records in a call's audio session (MOB-248).
    private var inCall = false

    static let settings: [String: Any] = [
        AVFormatIDKey: kAudioFormatMPEG4AAC,
        AVSampleRateKey: 16_000,
        AVNumberOfChannelsKey: 1,
        AVEncoderAudioQualityKey: AVAudioQuality.high.rawValue,
    ]

    struct DidntStart: LocalizedError {
        var errorDescription: String? { "It’s in use by something else." }
    }

    func allowed() async -> Bool {
        switch AVAudioApplication.shared.recordPermission {
        case .granted: true
        case .denied: false
        default: await AVAudioApplication.requestRecordPermission()
        }
    }

    func start() throws {
        let session = AVAudioSession.sharedInstance()
        // In a call, the prompt records in the call's session, which already
        // records (MOB-248); taking it over would stop the call's sound.
        inCall = Calls.app.soundOn
        if !inCall {
            try session.setCategory(.record, mode: .default)
            try session.setActive(true)
        }
        let recorder = try AVAudioRecorder(url: file, settings: Self.settings)
        recorder.isMeteringEnabled = true
        guard recorder.record() else {
            letGo()
            throw DidntStart()
        }
        self.recorder = recorder
    }

    /// The session goes back to what else wants it, unless a call has it.
    private func letGo() {
        if !inCall {
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
    }

    func level() -> Double {
        guard let recorder else { return 0 }
        recorder.updateMeters()
        // dBFS, quiet at -50 and loud at 0.
        return min(1, max(0, (Double(recorder.averagePower(forChannel: 0)) + 50) / 50))
    }

    func stop() throws -> Data {
        recorder?.stop()
        recorder = nil
        letGo()
        defer { try? FileManager.default.removeItem(at: file) }
        return try Data(contentsOf: file)
    }

    func cancel() {
        recorder?.stop()
        recorder?.deleteRecording()
        recorder = nil
        letGo()
    }
}

/// A debug build's stand-in for the microphone (`-NodusCannedMic`), for UI
/// tests and simulators with nothing to record: half a second of silence,
/// written as the microphone's m4a is, with a level that moves. The fake
/// machine's canned transcription gives the words.
@MainActor
final class CannedRecorder: Recorder {
    private let allowedToRecord: Bool
    private var started = Date.now

    init(allowed: Bool) {
        allowedToRecord = allowed
    }

    func allowed() async -> Bool {
        allowedToRecord
    }

    func start() throws {
        started = .now
    }

    func level() -> Double {
        0.45 + 0.35 * sin(Date.now.timeIntervalSince(started) * 7)
    }

    func stop() throws -> Data {
        let url = FileManager.default.temporaryDirectory.appending(path: "nodus-canned-\(UUID().uuidString).m4a")
        defer { try? FileManager.default.removeItem(at: url) }
        let file = try AVAudioFile(
            forWriting: url, settings: MicRecorder.settings, commonFormat: .pcmFormatFloat32, interleaved: false)
        let frames = AVAudioFrameCount(file.processingFormat.sampleRate / 2)
        guard let silence = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames) else {
            throw CocoaError(.fileWriteUnknown)
        }
        silence.frameLength = frames
        if let samples = silence.floatChannelData {
            for channel in 0..<Int(silence.format.channelCount) {
                samples[channel].update(repeating: 0, count: Int(frames))
            }
        }
        try file.write(from: silence)
        file.close()
        return try Data(contentsOf: url)
    }

    func cancel() {}
}

/// The mic beside Send (MOB-129, CHAT-030): round, Send's size. Red with the
/// level around it while it records; a spinner while the Mac turns it into
/// words.
struct MicButton: View {
    let mic: MicModel
    var id = "chat-mic"
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            ZStack {
                switch mic.phase {
                case .idle:
                    Image(systemName: "mic")
                        .font(.system(size: 16, weight: .medium))
                        .foregroundStyle(Theme.text2)
                case .recording:
                    Circle()
                        .strokeBorder(Theme.waiting, lineWidth: 2)
                        .opacity(0.35)
                        .scaleEffect(1 + mic.level * 0.4)
                        .animation(.easeOut(duration: 0.08), value: mic.level)
                    Circle().fill(Theme.waiting)
                    Image(systemName: "mic.fill")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(.white)
                case .transcribing:
                    ProgressView()
                        .controlSize(.small)
                }
            }
            .frame(width: 32, height: 32)
            .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .disabled(mic.phase == .transcribing)
        .accessibilityLabel(label)
        .accessibilityValue(mic.phase == .idle ? "" : "\(mic.phase)")
        .accessibilityIdentifier(id)
    }

    private var label: String {
        switch mic.phase {
        case .idle: "Speak"
        case .recording: "Stop and put the words in"
        case .transcribing: "Turning it into words"
        }
    }
}
