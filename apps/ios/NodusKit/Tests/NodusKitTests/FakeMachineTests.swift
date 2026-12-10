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

    init() async throws {
        let built = ProcessInfo.processInfo.environment["NODUS_FAKE_MACHINE"]
            .map { URL(filePath: $0) }
            ?? repository.appending(path: "target/debug/examples/fake-machine")
        guard FileManager.default.isExecutableFile(atPath: built.path(percentEncoded: false)) else {
            throw Missing(path: built.path(percentEncoded: false))
        }
        process.executableURL = built
        process.arguments = ["--fixtures", fixtures.path(percentEncoded: false), "--bind", "127.0.0.1:0"]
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
