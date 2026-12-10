import Foundation
import NodusKit
import Testing

@testable import Nodus

/// Replying (27 MOB-125…MOB-131): words said into the mic go in at the
/// caret, and the mic says plainly when it can't.
@Suite("Replying to a session")
struct ReplyTests {
    private let words = "Round the total once, at the end"

    /// `text` with the caret at `at` characters in, or what's between
    /// `at` and `to` selected.
    private func spoken(_ text: String, at: Int? = nil, to: Int? = nil) -> (text: String, caret: Int) {
        let range = at.map { at -> Range<String.Index> in
            text.index(text.startIndex, offsetBy: at)..<text.index(text.startIndex, offsetBy: to ?? at)
        }
        return Spoken.insert(words, into: text, at: range)
    }

    /// CHAT-030: at the caret, with a space between the words and the ones
    /// either side, and the caret after them.
    @Test func wordsGoInAtTheCaret() {
        #expect(spoken("") == (words, words.count))
        #expect(spoken("Fix it") == ("Fix it \(words)", 7 + words.count))
        #expect(spoken("Fix it", at: 0) == ("\(words) Fix it", words.count))
        #expect(spoken("Fix it", at: 4) == ("Fix \(words) it", 4 + words.count))
        #expect(spoken("Fix it ", at: 7) == ("Fix it \(words)", 7 + words.count))
        // No space before what ends a sentence.
        #expect(spoken("Fix it.", at: 6) == ("Fix it \(words).", 7 + words.count))
        // In place of what's selected.
        #expect(spoken("Fix it now", at: 4, to: 6) == ("Fix \(words) now", 4 + words.count))
        // Nothing said is nothing put in.
        #expect(Spoken.insert("  \n", into: "Fix it", at: nil) == ("Fix it", 6))
        #expect(Spoken.insert(" \(words)\n", into: "", at: nil) == (words, words.count))
    }

    /// Words said go in at the caret, which follows them.
    @MainActor
    @Test func theFieldTakesTheWords() {
        let machine = MachineModel(
            saved: SavedMachine(url: "http://127.0.0.1:9", name: "Studio", kind: .mac, pairedAt: .now),
            token: "dev", paired: false, store: store())
        defer { machine.close() }
        let reply = ReplyModel(ref: ChatRef(machine: machine.id, project: "p-shop", session: "s-5"), machine: machine)
        reply.text = "Fix it"
        reply.put(words)
        #expect(reply.text == "Fix it \(words)")
        guard case .selection(let caret) = reply.selection?.indices else {
            Issue.record("no caret")
            return
        }
        #expect(reply.text.distance(from: reply.text.startIndex, to: caret.lowerBound) == reply.text.count)
        #expect(caret.isEmpty)
    }

    /// MOB-130: with no Mac to transcribe, the mic says so, and records
    /// nothing. A Mac that can't be reached is none.
    @MainActor
    @Test func noMacNoVoice() async {
        let mic = MicModel(canned: .allowed)
        await mic.tap(mac: nil, projectId: nil) { _ in Issue.record("words with no Mac") }
        #expect(mic.problem == MicModel.Problem(text: "Voice goes through your Mac, and it can’t be reached."))
        #expect(mic.phase == .idle)

        let away = MachineModel(
            saved: SavedMachine(url: "http://127.0.0.1:9", name: "Studio", kind: .mac, pairedAt: .now),
            token: "dev", paired: false, store: store())
        defer { away.close() }
        #expect(Machines(store: store()).voice(for: away) == nil)
    }

    /// MOB-130: a microphone that isn't allowed says where to allow it.
    @MainActor
    @Test func aMicrophoneNotAllowed() async {
        let machine = MachineModel(
            saved: SavedMachine(url: "http://127.0.0.1:9", name: "Studio", kind: .mac, pairedAt: .now),
            token: "dev", paired: false, store: store())
        defer { machine.close() }
        let mic = MicModel(canned: .denied)
        await mic.tap(mac: machine, projectId: nil) { _ in }
        #expect(mic.problem == MicModel.Problem(text: "Allow the microphone for Nodus in Settings.", settings: true))
        #expect(mic.phase == .idle)
    }

    /// The canned microphone records an m4a, as the real one does.
    @MainActor
    @Test func theCannedMicrophoneRecordsAnM4a() throws {
        let recorder = CannedRecorder(allowed: true)
        try recorder.start()
        let audio = try recorder.stop()
        #expect(audio.count > 100)
        // An MPEG-4 file: its first box is `ftyp`.
        #expect(String(decoding: audio[4..<8], as: UTF8.self) == "ftyp")
    }

    /// `-NodusCannedMic` stands in for the microphone in a debug build.
    @Test func theLaunchArgumentsCanCanTheMic() {
        #expect(DevFlags.cannedMic(arguments: ["Nodus", "-NodusCannedMic"]) == .allowed)
        #expect(DevFlags.cannedMic(arguments: ["Nodus", "-NodusCannedMic", "denied"]) == .denied)
        #expect(DevFlags.cannedMic(arguments: ["Nodus", "-NodusCannedMic", "-NodusForgetMachines"]) == .allowed)
        #expect(DevFlags.cannedMic(arguments: ["Nodus"]) == nil)
    }

    /// A store of its own, gone after the test.
    private func store() -> MachineStore {
        MachineStore(
            folder: FileManager.default.temporaryDirectory.appending(path: "nodus-tests-\(UUID().uuidString)"),
            service: "dev.saleem.nodus.ios.tests.\(UUID().uuidString)")
    }
}
