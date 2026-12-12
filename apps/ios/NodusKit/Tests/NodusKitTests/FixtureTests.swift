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
    "answers/voice/transcribe.json": { _ = try fixture($0, as: TranscribeResult.self) },
    "chat-entries.json": { _ = try fixture($0, as: [ChatEntry].self) },
    "rails-glance.json": { _ = try fixture($0, as: [RailGlance].self) },
    "board-scene.json": { _ = try fixture($0, as: BoardScene.self) },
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
        // A Mac's boards have no call (MOB-041, MOB-240).
        #expect(!hello.calls)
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

    /// Shop's three rails (S16), as Rust reads them for the Rails tab
    /// (MOB-180, MOB-181): counts, tickets in needs order with what each is
    /// doing and the session a tap opens, the places of those that moved
    /// on last, and Release's footer.
    @Test func shopsRails() throws {
        let rails = try fixture("rails-glance.json", as: [RailGlance].self)
        #expect(rails.map(\.name) == ["Building", "Review", "Release"])
        let building = rails[0]
        #expect(building.counts.map(\.text) == ["2 waiting", "1 needs you", "3 moved on"])
        #expect(building.counts.map { $0.needsYou == true } == [false, true, false])
        #expect(building.tickets.map(\.label) == ["T-4", "T-6", "T-5", "T-1", "T-2", "T-3"])
        let t4 = building.tickets[0]
        #expect(t4.status == .needsYou)
        #expect(t4.needsYou == true)
        #expect(t4.state == "Needs you: Checks failed: the export test")
        #expect(t4.sessionId == "s-4")
        #expect(building.tickets[1].sessionId == nil)
        #expect(building.tickets[2].state == "Waiting for T-4")
        #expect(building.tickets[2].unmet == true)
        #expect(building.tickets[3].status == .movedOn)
        #expect(building.tickets[3].state == "Moved on to Review")
        #expect(building.footer == nil)
        #expect(rails[1].tickets.first?.status == .checking)
        #expect(rails[2].footer?.text == "Paused")
        #expect(rails[2].counts.map(\.text) == ["1 waiting", "1 done"])
    }

    /// The board read from a `board:load` answer gives its rails too.
    @Test func aBoardsRailsReadInRust() throws {
        let answer = try String(
            contentsOf: fixtures.appending(path: "answers/board/load/p-shop.json"), encoding: .utf8)
        let rails = try RailGlance.of(board: answer, now: Date(timeIntervalSince1970: 1_765_270_800))
        #expect(rails == (try fixture("rails-glance.json", as: [RailGlance].self)))
        let site = try String(
            contentsOf: fixtures.appending(path: "answers/board/load/p-site.json"), encoding: .utf8)
        #expect(try RailGlance.of(board: site).isEmpty)
        #expect(throws: RailsError.self) { try RailGlance.of(board: "{}") }
    }

    /// Shop's board (S17) as Rust reads it for the Board tab (MOB-202):
    /// one of each kind, in the Mac's order, and what Fit shows.
    @Test func shopsBoard() throws {
        let scene = try fixture("board-scene.json", as: BoardScene.self)
        #expect(scene.minZoom == 0.1 && scene.maxZoom == 2)
        #expect(scene.fit == BoardRect(x: -24, y: -44, w: 1004, h: 1538))
        let kinds = scene.items.map { $0.id.split(separator: "-").first.map(String.init) ?? "" }
        #expect(kinds.first == "frame" && kinds.last == "ink")
        #expect(Set(kinds) == ["frame", "rail", "card", "view", "tile", "ticket", "shape", "note", "link", "ink"])
        let cards = scene.items.compactMap { if case .card(let card) = $0 { card } else { nil } }
        #expect(cards.map(\.id) == ["s-1", "s-3", "s-5", "s-7"])
        #expect(cards[0].status == .waiting)
        #expect(cards[3].terminal && cards[3].previewKind == "path")
        let lanes = scene.items.compactMap { if case .rail(let lane) = $0 { lane } else { nil } }
        #expect(lanes.map(\.name) == ["Building", "Review", "Release"])
        #expect(lanes[0].chips.first { $0.label == "T-4" }?.needsYou == true)
        let picture = scene.items.compactMap { if case .shape(let shape) = $0, shape.shape == "image" { shape } else { nil } }
        #expect(picture.first?.image == "3f1b6a2c-0d4e-4a51-9c7e-8b2f5d1e6a90.png")
        // The board read from a `board:load` answer is the same.
        let answer = try String(
            contentsOf: fixtures.appending(path: "answers/board/load/p-shop.json"), encoding: .utf8)
        #expect(try BoardScene.of(board: answer, now: Date(timeIntervalSince1970: 1_765_270_800)) == scene)
        // It goes in a snapshot and comes back.
        let kept = try JSONDecoder().decode(BoardScene.self, from: JSONEncoder().encode(scene))
        #expect(kept == scene)
        // MOB-208: a status event changes a card's dot.
        var changed = scene
        changed.set(status: .working, live: true, of: "s-1")
        #expect(changed.items.contains { if case .card(let c) = $0 { c.id == "s-1" && c.status == .working } else { false } })
        // MOB-201: Fit, as the Mac's Zoom to fit.
        let fitted = try #require(scene.fitted(in: CGSize(width: 400, height: 700)))
        #expect(fitted.zoom > 0.2 && fitted.zoom < 0.4)
        #expect(BoardScene(fit: nil, minZoom: 0.1, maxZoom: 2, items: []).fitted(in: CGSize(width: 1, height: 1)) == nil)
    }

    /// SRV-180, MOB-205: a server's `presence` event names who else is on a
    /// board.
    @Test func whoElseIsOnTheBoard() throws {
        let events = try fixture("states/box/events.json", as: [MachineEvent].self)
        let peers = events.compactMap { if case .presence(let project, let peers) = $0, project == "p-api" { peers } else { nil } }
        #expect(peers.first?.map(\.login) == ["sam", "ana"])
        #expect(peers.first?.first?.cursor == PresenceCursor(x: 420, y: 150))
        #expect(peers.first?.first?.color.hasPrefix("#") == true)
    }

    /// SRV-192, MOB-241: a server's `call` event names who's in a board's
    /// call, in the order they joined, with the board each has open.
    @Test func whoIsInTheCall() throws {
        let events = try fixture("states/box/events.json", as: [MachineEvent].self)
        let rosters = events.compactMap { if case .call(let roster) = $0 { roster } else { nil } }
        #expect(rosters.map(\.project) == ["p-api"])
        let people = try #require(rosters.first?.people)
        #expect(people.map(\.login) == ["sam", "ana"])
        #expect(people.map(\.slot) == [0, 1])
        #expect(people.map(\.board) == ["p-api", "p-docs"])
        #expect(people.allSatisfy { !$0.prompting })
        // A server from before prompting leaves it out (SRV-192).
        let json = #"{"ev":"call","p":{"project":"p","people":[{"login":"a","device":"d","slot":3,"board":null}]}}"#
        let older = try JSONDecoder().decode(MachineEvent.self, from: Data(json.utf8))
        #expect(older == .call(CallRoster(project: "p", people: [CallPerson(login: "a", device: "d", slot: 3)])))
    }

    /// The fake machine's states (S10): nothing, many, and a server.
    @Test func theStates() throws {
        #expect(try fixture("states/none/answers/needs/list.json", as: [Need].self).isEmpty)
        #expect(try fixture("states/many/answers/needs/list.json", as: [Need].self).count >= 12)
        let box = try fixture("states/box/hello.json", as: Hello.self)
        #expect(box.name == "Box")
        #expect(box.kind == .server)
        #expect(box.calls)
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
        let queue = [QueuedPrompt(id: "q-1", text: "Then add a test for it", at: 1_765_270_680_000)]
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

    /// MOB-120: one chat entry of each kind, as the domain writes them.
    @Test func chatEntries() throws {
        let entries = try fixture("chat-entries.json", as: [ChatEntry].self)
        #expect(entries.count == 15)
        guard case .user(let typed) = entries[0], case .user(let queued) = entries[1],
            case .user(let sent) = entries[2], case .user(let answered) = entries[3]
        else {
            Issue.record("the user's four messages: \(entries[0...3])")
            return
        }
        #expect(typed.text == "Move the rounding into one place" && !typed.queued && !typed.midTurn)
        #expect(queued.queued && sent.midTurn)
        #expect(answered.answers?.to == "toolu_ask")
        #expect(answered.answers?.answers["Round where?"]?.string == "Once, on the order total")
        guard case .words(let words) = entries[4], case .tool(let edit) = entries[5],
            case .tool(let test) = entries[6], case .tool(let lint) = entries[7]
        else {
            Issue.record("Claude's words and three tools: \(entries[4...7])")
            return
        }
        #expect(words.markdown.contains("**rounded before**"))
        #expect(edit.name == "Edit" && edit.detail == "total.ts" && edit.done && !edit.failed)
        #expect(edit.changes == LineChanges(added: 5, removed: 2))
        #expect(test.failed && test.done)
        #expect(!lint.done && lint.changes == nil)
        guard case .visual(let visual) = entries[8], case .questions(let form) = entries[9],
            case .page(let page) = entries[10], case .consult(let consult) = entries[11],
            case .notice(let notice) = entries[12], case .apiError(let passing) = entries[13],
            case .apiError(let limit) = entries[14]
        else {
            Issue.record("the rest: \(entries[8...])")
            return
        }
        #expect(visual.spec["title"]?.string == "Orders a day")
        #expect(form.spec["title"]?.string == "Where the rounding goes")
        #expect(form.answered?["Round where?"]?.text == "Once, on the order total")
        #expect(page.title == "Three checkouts" && page.viewId == "v-1" && page.answered == nil)
        #expect(consult.consult.consultant == "ux")
        #expect(consult.consult.rounds.first?.answer == "Keep the total on one line.")
        #expect(notice.text == "Interrupted")
        #expect(passing.passing && !limit.passing)
        #expect(entries.map(\.id).count == Set(entries.map(\.id)).count)
    }

    /// An entry from a newer machine is kept by its kind, and every entry
    /// goes back out as it came in, for a chat's snapshot (MOB-102).
    @Test func chatEntriesRoundTrip() throws {
        let entries = try fixture("chat-entries.json", as: [ChatEntry].self)
        let again = try JSONDecoder().decode([ChatEntry].self, from: JSONEncoder().encode(entries))
        #expect(again == entries)
        let json = #"{"kind":"drawing","id":"d-1","at":5,"strokes":[]}"#
        let newer = try JSONDecoder().decode(ChatEntry.self, from: Data(json.utf8))
        #expect(newer == .other(.init(id: "d-1", at: 5, kind: "drawing")))
        #expect(try JSONDecoder().decode(ChatEntry.self, from: JSONEncoder().encode(newer)) == newer)
    }

    @Test func aTranscription() throws {
        let words = try fixture("answers/voice/transcribe.json", as: TranscribeResult.self)
        #expect(words == .text("Round the total once, at the end"))
        let failed = #"{"error":"No key","keyProblem":true}"#
        let result = try JSONDecoder().decode(TranscribeResult.self, from: Data(failed.utf8))
        #expect(result == .failed(error: "No key", keyProblem: true))
    }
}
