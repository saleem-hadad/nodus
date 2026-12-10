import Foundation
import Testing

@testable import NodusKit

/// The repository, from this file's place in it.
let repository = URL(filePath: #filePath)
    .deletingLastPathComponent()  // NodusKitTests
    .deletingLastPathComponent()  // Tests
    .deletingLastPathComponent()  // NodusKit
    .deletingLastPathComponent()  // ios
    .deletingLastPathComponent()  // apps
    .deletingLastPathComponent()

/// apps/ios/Fixtures, which crates/nodus-mobile/tests/fixtures.rs writes from
/// the domain's own values (27 MOB-192).
let fixtures = repository.appending(path: "apps/ios/Fixtures")

func fixture<T: Decodable>(_ path: String, as _: T.Type = T.self) throws -> T {
    try JSONDecoder().decode(T.self, from: Data(contentsOf: fixtures.appending(path: path)))
}

/// Each kind of fixture's decoding, by its path with any state's folder
/// (`states/<state>/`) and project (`answers/<group>/<name>/<projectId>.json`)
/// taken off: a fixture the Rust test writes and no test here reads fails
/// `everyFixtureIsDecoded`.
let decoders: [String: @Sendable (String) throws -> Void] = [
    "hello.json": { _ = try fixture($0, as: Hello.self) },
    "events.json": { _ = try fixture($0, as: [MachineEvent].self) },
    "answers/projects/list.json": { _ = try fixture($0, as: [Project].self) },
    "answers/projects/stats.json": { _ = try fixture($0, as: [String: ProjectStats].self) },
    "answers/needs/list.json": { _ = try fixture($0, as: [Need].self) },
    "answers/board/load/<projectId>.json": { _ = try fixture($0, as: BoardSnapshot.self) },
    "answers/session/queue.json": { _ = try fixture($0, as: [QueuedPrompt].self) },
    "answers/voice/transcribe.json": { _ = try fixture($0, as: TranscribeResult.self) },
]

/// The kind of fixture at `path`, as `decoders` names it.
func kind(of path: String) -> String {
    var parts = path.split(separator: "/").map(String.init)
    if parts.first == "states", parts.count > 2 {
        parts.removeFirst(2)
    }
    if parts.first == "answers", parts.count == 4 {
        parts[3] = "<projectId>.json"
    }
    return parts.joined(separator: "/")
}

@Suite("The Rust fixtures decode")
struct FixtureTests {
    @Test func everyFixtureIsDecoded() throws {
        let files = FileManager.default.enumerator(at: fixtures, includingPropertiesForKeys: nil)!
        let found = files.compactMap { ($0 as? URL)?.path(percentEncoded: false) }
            .filter { $0.hasSuffix(".json") }
            .map { String($0.dropFirst(fixtures.path(percentEncoded: false).count)).trimmingPrefix("/") }
            .map(String.init)
        #expect(Set(found.map(kind(of:))) == Set(decoders.keys))
        for path in found {
            #expect(throws: Never.self, "\(path)") { try decoders[kind(of: path)]?(path) }
        }
    }

    @Test func theMachinesHello() throws {
        let hello = try fixture("hello.json", as: Hello.self)
        #expect(hello.name == "Studio")
        #expect(hello.kind == .mac)
        #expect(hello.protocol == 2)
        #expect(!hello.needsSetup)
        #expect(hello.features.contains("pairing"))
        #expect(hello.calls)
    }

    /// MOB-041, SRV-222, SRV-187: a server leaves out its kind, its features
    /// and its calls.
    @Test func anOlderServersHello() throws {
        let json = #"{"name":"box","version":"1.0.20","protocol":2,"needsSetup":true}"#
        let hello = try JSONDecoder().decode(Hello.self, from: Data(json.utf8))
        #expect(hello.kind == .server)
        #expect(hello.features.isEmpty)
        #expect(!hello.calls)
    }

    @Test func projectsAndTheirCounts() throws {
        let projects = try fixture("answers/projects/list.json", as: [Project].self)
        #expect(projects.map(\.name) == ["Shop", "Website", "Prototype"])
        #expect(projects[0].color == .orange)
        #expect(projects[0].worktrees == true)
        #expect(projects[0].openedAt != nil)
        #expect(projects[1].groupId == "g-web")
        #expect(projects[2].archived == true)
        let stats = try fixture("answers/projects/stats.json", as: [String: ProjectStats].self)
        #expect(stats["p-shop"]?.waiting == 2)
        #expect(stats["p-site"]?.waiting == 0)
        #expect(stats["p-site"]?.running.terminals == 1)
        #expect(stats["p-old"]?.total == 0)
    }

    /// MOB-060, MOB-061: one of each kind, oldest first.
    @Test func whatNeedsYou() throws {
        let needs = try fixture("answers/needs/list.json", as: [Need].self)
        #expect(needs.map(\.kind) == [.ticket, .waiting, .form, .view])
        #expect(needs.map(\.since) == needs.map(\.since).sorted())
        #expect(needs[0].ticketId == "t-4")
        #expect(needs[1].sessionId == "s-1")
        #expect(needs[3].viewId == "v-sales")
    }

    /// `board:load` (S10): the cards, their node's fields flattened in,
    /// with the ones the board doesn't draw.
    @Test func aProjectsBoard() throws {
        let board = try fixture("answers/board/load/p-shop.json", as: BoardSnapshot.self)
        #expect(board.project.id == "p-shop")
        let cards = Dictionary(uniqueKeysWithValues: board.cards.map { ($0.sessionId, $0) })
        #expect(cards["s-1"]?.status == .waiting)
        #expect(cards["s-1"]?.live == true)
        #expect(cards["s-1"]?.meta?.title == "Fix the checkout total")
        #expect(cards["s-3"]?.status == .working)
        #expect(cards["s-3"]?.meta?.lastAssistantText?.isEmpty == false)
        #expect(cards["s-4"]?.rail == "r-build")
        #expect(cards["s-7"]?.kind == .terminal)
        #expect(cards["s-8"]?.archived == true)
        let site = try fixture("answers/board/load/p-site.json", as: BoardSnapshot.self)
        #expect(site.cards.first { $0.sessionId == "s-6" }?.viewOf == "v-sales")
    }

    /// The fake machine's states (S10): nothing, many, and a server.
    @Test func theStates() throws {
        #expect(try fixture("states/none/answers/needs/list.json", as: [Need].self).isEmpty)
        #expect(try fixture("states/many/answers/needs/list.json", as: [Need].self).count >= 12)
        let box = try fixture("states/box/hello.json", as: Hello.self)
        #expect(box.name == "Box")
        #expect(box.kind == .server)
        #expect(kind(of: "states/many/answers/board/load/p-data.json") == "answers/board/load/<projectId>.json")
    }

    /// A newer machine's kind of need, or colour, still decodes.
    @Test func valuesThisVersionDoesntKnow() throws {
        let json = #"{"kind":"call","projectId":"p","projectName":"P","title":"Join","since":1}"#
        let need = try JSONDecoder().decode(Need.self, from: Data(json.utf8))
        #expect(need.kind == NeedKind(rawValue: "call"))
        #expect(need.kind != .waiting)
    }

    @Test func theEventsAsASocketOpens() throws {
        let events = try fixture("events.json", as: [MachineEvent].self)
        let needs = try fixture("answers/needs/list.json", as: [Need].self)
        let queue = try fixture("answers/session/queue.json", as: [QueuedPrompt].self)
        #expect(
            events == [
                .status(sessionId: "s-1", status: .waiting, live: true),
                .needs(needs),
                .queue(sessionId: "s-1", items: queue),
                .boardChanged(projectId: "p-shop"),
            ])
        let other = #"{"ev":"pty-data","p":{"sessionId":"s-1","data":"x"}}"#
        #expect(try JSONDecoder().decode(MachineEvent.self, from: Data(other.utf8)) == .other("pty-data"))
    }

    @Test func aTranscription() throws {
        let words = try fixture("answers/voice/transcribe.json", as: TranscribeResult.self)
        #expect(words == .text("Round the total once, at the end"))
        let failed = #"{"error":"No key","keyProblem":true}"#
        let result = try JSONDecoder().decode(TranscribeResult.self, from: Data(failed.utf8))
        #expect(result == .failed(error: "No key", keyProblem: true))
    }
}
