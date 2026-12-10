#if os(macOS)
import Foundation
import Testing

@testable import NodusKit

/// The fake machine (27 MOB-197), started for one test on a free port and
/// stopped with it. `build-rust.sh` builds it; `NODUS_FAKE_MACHINE` names
/// another build.
final class FakeMachine {
    let process = Process()
    let url: String

    /// One answering from `state`, one of the fixtures' `states/`, or from
    /// the fixtures as they are.
    init(state: String? = nil) async throws {
        let built = ProcessInfo.processInfo.environment["NODUS_FAKE_MACHINE"]
            .map { URL(filePath: $0) }
            ?? repository.appending(path: "target/debug/examples/fake-machine")
        guard FileManager.default.isExecutableFile(atPath: built.path(percentEncoded: false)) else {
            throw Missing(path: built.path(percentEncoded: false))
        }
        process.executableURL = built
        process.arguments = ["--fixtures", fixtures.path(percentEncoded: false), "--bind", "127.0.0.1:0"]
            + (state.map { ["--state", $0] } ?? [])
        let output = Pipe()
        process.standardOutput = output
        try process.run()
        // "Fake machine listening on http://127.0.0.1:<port> with token dev, …"
        var said: String?
        for try await line in output.fileHandleForReading.bytes.lines {
            said = line
            break
        }
        guard let url = said?.split(separator: " ").first(where: { $0.hasPrefix("http://") }) else {
            process.terminate()
            throw Missing(path: "its address, in \(said ?? "nothing")")
        }
        self.url = String(url)
    }

    /// Stops it. Each test does so as it ends, which also keeps it alive
    /// until then.
    func stop() {
        if process.isRunning {
            process.terminate()
        }
    }

    deinit {
        stop()
    }

    struct Missing: Error, CustomStringConvertible {
        let path: String
        var description: String { "No fake machine: \(path). Run apps/ios/scripts/build-rust.sh first." }
    }
}

/// What a connection has heard so far.
actor Heard {
    var updates: [MachineUpdate] = []

    func add(_ update: MachineUpdate) {
        updates.append(update)
    }

    var events: [MachineEvent] {
        updates.compactMap { if case .event(let event) = $0 { event } else { nil } }
    }
}

/// Listens to `connection` for as long as it's open.
func listen(to connection: MachineConnection) -> Heard {
    let heard = Heard()
    Task {
        for await update in connection.updates {
            await heard.add(update)
        }
    }
    return heard
}

/// Waits up to `seconds` for `done`.
func eventually(within seconds: Double = 20, _ done: () async -> Bool) async throws -> Bool {
    let deadline = ContinuousClock.now + .seconds(seconds)
    while ContinuousClock.now < deadline {
        if await done() {
            return true
        }
        try await Task.sleep(for: .milliseconds(50))
    }
    return false
}

@Suite("The fake machine, through the Rust Machine", .timeLimit(.minutes(1)))
struct FakeMachineTests {
    /// MOB-190: the proof, the socket, `projects:list`, and the fixtures'
    /// events as the socket opens.
    @Test func connectsAndListsTheProjects() async throws {
        let fake = try await FakeMachine()
        defer { fake.stop() }
        let connection = MachineConnection(url: fake.url, token: "dev")
        defer { connection.close() }
        let heard = listen(to: connection)
        #expect(connection.url == fake.url)

        #expect(try await eventually { connection.status.state == .connected })
        #expect(connection.hello?.name == "Studio")
        #expect(connection.hello?.kind == .mac)

        let projects = try await connection.call("projects:list", as: [Project].self)
        #expect(projects == (try fixture("answers/projects/list.json", as: [Project].self)))

        let needs = try fixture("answers/needs/list.json", as: [Need].self)
        #expect(try await eventually { await heard.events.contains(.needs(needs)) })
    }

    /// The other answers decode as they come over the wire: counts, a chat
    /// chunk and a Mac's transcription (MOB-038).
    @Test func answersDecodeAsTheyCome() async throws {
        let fake = try await FakeMachine()
        defer { fake.stop() }
        let connection = MachineConnection(url: fake.url, token: "dev")
        defer { connection.close() }
        #expect(try await eventually { connection.status.state == .connected })

        let stats = try await connection.call("projects:stats", as: [String: ProjectStats].self)
        #expect(stats["p-shop"]?.working == 1)

        struct Chat: Encodable {
            var projectId = "p-shop"
            var sessionId = "s-1"
            var file = ""
            var offset: UInt64 = 0
        }
        let chunk = try await connection.call("session:chat", Chat(), as: ChatChunk.self)
        let transcript = try String(contentsOf: fixtures.appending(path: "chats/s-1.jsonl"), encoding: .utf8)
        #expect(chunk.text == transcript)
        #expect(chunk.offset == UInt64(transcript.utf8.count))
        #expect(!chunk.more)
        let next = try await connection.call(
            "session:chat", Chat(file: chunk.file, offset: chunk.offset), as: ChatChunk.self)
        #expect(next.text.isEmpty)

        struct Recording: Encodable {
            var audio = "AAAA"
            var mimeType = "audio/mp4"
        }
        let words = try await connection.call("voice:transcribe", Recording(), as: TranscribeResult.self)
        #expect(words == .text("Round the total once, at the end"))

        await #expect(throws: MachineError.Call(channel: "rails:retry", message: "The fake machine has no answer for rails:retry")) {
            let _: [String] = try await connection.call("rails:retry")
        }
    }

    /// MOB-120, MOB-122: a long chat through the Rust `ChatReader`, decoded
    /// as it crosses: the newest entries, then more of them, with what the
    /// user's messages show.
    @Test func aLongChat() async throws {
        let fake = try await FakeMachine()
        defer { fake.stop() }
        let connection = MachineConnection(url: fake.url, token: "dev")
        defer { connection.close() }
        #expect(try await eventually { connection.status.state == .connected })

        let chat = SessionChat(connection, projectId: "p-shop", sessionId: "s-3")
        #expect(try chat.newest(60) == ChatPage(total: 0, entries: []))
        #expect(try await chat.read())
        let first = try chat.newest(60)
        #expect(first.total > 60)
        #expect(first.entries.count == 60)
        let more = try chat.newest(120)
        #expect(Array(more.entries.suffix(60)) == first.entries)
        #expect(more.entries.count == min(120, first.total))

        let all = try chat.newest(first.total).entries
        #expect(all.contains { if case .apiError(let error) = $0 { error.passing } else { false } })
        #expect(all.contains { if case .user(let user) = $0 { user.answers != nil } else { false } })
        #expect(all.contains { if case .tool(let tool) = $0 { tool.failed } else { false } })
        guard case .tool(let last) = all.last else {
            Issue.record("the last entry is \(String(describing: all.last))")
            return
        }
        #expect(last.detail == "npm run lint" && !last.done)
        #expect(
            try chat.newest(first.total).shown["l-1"]
                == Shown(words: "Get the shop running on my Mac first, and check its tests pass."))
        #expect(try await !chat.read(), "nothing new")
    }

    /// MOB-140…MOB-143: s-2's visual and form come read beside its entries,
    /// a form's answers go as the Mac's envelope, and its page comes from
    /// the machine with the board's theme and the page's bridge in it.
    @Test func formsVisualsAndPages() async throws {
        let fake = try await FakeMachine()
        defer { fake.stop() }
        let connection = MachineConnection(url: fake.url, token: "dev")
        defer { connection.close() }
        #expect(try await eventually { connection.status.state == .connected })

        let chat = SessionChat(connection, projectId: "p-site", sessionId: "s-2")
        #expect(try await chat.read())
        let page = try chat.newest(60)
        guard case .visual(let visualEntry) = page.entries[2], case .page(let pageEntry) = page.entries[4],
            case .questions(let questions) = page.entries[5]
        else {
            Issue.record("s-2's entries are \(page.entries)")
            return
        }
        guard case .visual(let visual) = page.shows[visualEntry.id], case .form(let form) = page.shows[questions.id]
        else {
            Issue.record("s-2's shows are \(page.shows)")
            return
        }
        #expect(visual.title == "Landing page this week")
        guard case .chart(let plot) = visual.rows[1].body, case .table(let table) = visual.rows[2].body else {
            Issue.record("the visual's parts are \(visual.rows)")
            return
        }
        #expect(plot.keys == ["Search", "Direct", "Social"])
        #expect(plot.x?.categories?.first == "Mon")
        #expect(plot.marks.first?.at == .category("Mon"))
        #expect(table.numeric == [false, true, true])
        #expect(form.questions.map(\.choices.count) == [4, 4, 0])

        var state = FormState(form)
        state.toggle(0, 1, multiple: false)
        state.toggle(1, 0, multiple: true)
        state.toggle(1, 2, multiple: true)
        state.texts[2] = "Shorter"
        let message = try FormAnswers.message(to: questions.id, spec: questions.spec, state: state)
        #expect(message.hasPrefix("<nodus-answers to=\"\(questions.id)\" title=\"Pick the hero image\">\n"))
        #expect(message.contains("\"hero\": \"Harbour\""))
        #expect(message.contains("\"headline\": \"Shorter\""))

        let view = try #require(pageEntry.viewId)
        let file = try await connection.download(view)
        #expect(file.status == 200)
        #expect(file.contentType == "text/html; charset=utf-8")
        let html = String(decoding: file.body, as: UTF8.self)
        #expect(html.contains("--nodus-bg:") && html.contains("nodus.submit"))
    }

    /// MOB-144…MOB-146: in `states/dialog`, s-1's screen shows a permission
    /// ask, read through the Rust `Screen` at the session's size; `Yes`
    /// sends its number, and the dialog goes.
    @Test func aPermissionAskOnTheScreen() async throws {
        let fake = try await FakeMachine(state: "dialog")
        defer { fake.stop() }
        let connection = MachineConnection(url: fake.url, token: "dev")
        defer { connection.close() }
        let screen = SessionScreen(connection, projectId: "p-shop", sessionId: "s-1")
        defer { screen.close() }
        var dialogs = screen.dialogs.makeAsyncIterator()

        let asked = try #require(await dialogs.next() ?? nil)
        #expect(asked.question.last == "Do you want to proceed?")
        #expect(asked.options.map(\.label) == ["Yes", "Yes, and don’t ask again for: python3 *", "No"])
        #expect(asked.options.map(\.keys) == ["1", "2", "3"])
        #expect(asked.cancels)
        #expect(screen.lines.cols == 100 && screen.lines.rows == 30)
        #expect(try await screen.pick("Yes") == "1")
        let gone = await dialogs.next()
        #expect(gone == .some(nil))
        #expect(screen.dialog == nil)
    }

    /// SRV-030: a token the machine doesn't keep never reaches it, and the
    /// status says why; calls fail at once.
    @Test func aTokenTheMachineDoesntKeep() async throws {
        let fake = try await FakeMachine()
        defer { fake.stop() }
        let connection = MachineConnection(url: fake.url, token: "not-the-token")
        defer { connection.close() }
        #expect(try await eventually { connection.status.state == .offline })
        #expect(connection.status.error == "The server turned down this device's token")
        await #expect(throws: MachineError.Call(channel: "projects:list", message: "Not connected to the server")) {
            let _: [Project] = try await connection.call("projects:list")
        }
    }
}
#endif
