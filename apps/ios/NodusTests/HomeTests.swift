import Foundation
import NodusKit
import Testing

@testable import Nodus

/// The home's wording and order (27 MOB-103…MOB-116), from the fixtures the
/// fake machine serves.
@Suite("What needs you and a project's sessions")
struct HomeTests {
    private func fixture<T: Decodable>(_ path: String, as _: T.Type = T.self) throws -> T {
        let file = repository.appending(path: "apps/ios/Fixtures/\(path)")
        return try JSONDecoder().decode(T.self, from: Data(contentsOf: file))
    }

    /// A store of its own, gone after the test.
    private func store() -> MachineStore {
        let id = UUID().uuidString
        return MachineStore(
            folder: FileManager.default.temporaryDirectory.appending(path: "nodus-tests-\(id)"),
            service: "dev.saleem.nodus.ios.tests.\(id)")
    }

    /// MOB-104: `now`, minutes, hours, then `Yesterday`, days and the date.
    @Test func howLongSomethingHasWaited() {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "Europe/London")!
        let locale = Locale(identifier: "en_GB")
        // 10 December 2026, 14:02 in London.
        let now = Date(timeIntervalSince1970: 1_796_911_320)
        let ago = { (seconds: Double) in
            Waited.text(since: now.addingTimeInterval(-seconds), now: now, calendar: calendar, locale: locale)
        }
        #expect(ago(20) == "now")
        #expect(ago(4 * 60) == "4m")
        #expect(ago(59 * 60) == "59m")
        #expect(ago(2 * 3600 + 5 * 60) == "2h")
        #expect(ago(23 * 3600) == "23h")
        #expect(ago(26 * 3600) == "Yesterday")
        #expect(ago(3 * 24 * 3600) == "3d")
        #expect(ago(9 * 24 * 3600) == "1 Dec")
    }

    /// MOB-105: why each kind needs you; a page isn't a form.
    @Test func theReasons() throws {
        let needs = try fixture("answers/needs/list.json", as: [Need].self)
        #expect(needs.map(Reason.of) == ["Needs you", "Waiting on you", "A form to fill in", "Its Claude needs you"])
        let page = #"{"kind":"form","projectId":"p","projectName":"P","viewId":"v","title":"Pick","since":1}"#
        #expect(Reason.of(try JSONDecoder().decode(Need.self, from: Data(page.utf8))) == "A page to answer")
        #expect(HomeTitle.text(0) == "What needs you")
        #expect(HomeTitle.text(3) == "What needs you · 3")
    }

    /// MOB-103: one list across machines, longest waiting first, whichever
    /// machine each is on.
    @MainActor
    @Test func oneListAcrossMachinesLongestWaitingFirst() throws {
        let store = store()
        defer { store.forgetEverything() }
        let saved = { (url: String) in SavedMachine(url: url, name: url, kind: .server, pairedAt: .now) }
        let studio = MachineModel(saved: saved("http://127.0.0.1:9"), token: "t", paired: false, store: store)
        let box = MachineModel(saved: saved("http://127.0.0.1:8"), token: "t", paired: false, store: store)
        defer {
            studio.close()
            box.close()
        }
        let many = try fixture("states/many/answers/needs/list.json", as: [Need].self)
        let server = try fixture("states/box/answers/needs/list.json", as: [Need].self)
        let rows = NeedRow.all([(studio, many), (box, server)])
        #expect(rows.count == many.count + server.count)
        #expect(rows.map(\.need.since) == rows.map(\.need.since).sorted())
        #expect(rows.first?.need.title == "T-12 Retry failed payments")
        #expect(rows.first { $0.need.projectId == "p-api" }?.machine === box)
        #expect(Set(rows.map(\.id)).count == rows.count)
    }

    /// MOB-116: the board's Claude cards, the most recently active first;
    /// not a rail's session, a terminal, an archived card or a view's
    /// brain. MOB-109: what's working, rails' sessions too.
    @Test func aProjectsSessions() throws {
        let shop = try fixture("answers/board/load/p-shop.json", as: BoardSnapshot.self)
        let listed = SessionOrder.listed(shop.cards)
        #expect(listed.map(\.sessionId) == ["s-3", "s-1", "s-5"])
        #expect(
            listed.map(\.cardTitle) == ["Move the totals into one place", "Fix the checkout total", "Tidy the README"])
        #expect(listed[1].lastLine?.hasPrefix("Each line is rounded before") == true)
        #expect(shop.cards.filter(\.workingNow).map(\.sessionId) == ["s-3"])
        let site = try fixture("answers/board/load/p-site.json", as: BoardSnapshot.self)
        #expect(!SessionOrder.listed(site.cards).contains { $0.sessionId == "s-6" })
        #expect(site.cards.filter(\.workingNow).map(\.sessionId) == ["s-9"])
    }

    /// The board's own title for a card, and a last line without Markdown.
    @Test func aCardsTitleAndLastLine() throws {
        let json = #"""
            {"sessionId":"s","archived":false,"createdAt":1,"status":"done","live":false,
             "meta":{"title":"From the transcript","updatedAt":2,
                     "lastAssistantText":"Rounded **once**,\n\nat `the end`."}}
            """#
        var card = try JSONDecoder().decode(SessionCard.self, from: Data(json.utf8))
        #expect(card.cardTitle == "From the transcript")
        #expect(card.lastLine == "Rounded once, at the end.")
        card.title = "Mine"
        #expect(card.cardTitle == "Mine")
        card.title = ""
        card.meta = nil
        #expect(card.cardTitle == "New session")
        #expect(card.lastLine == nil)
    }

    /// MOB-070: a server from before turns `needs:list` down as a call it
    /// doesn't know.
    @Test func aMachineThatDoesntKnowNeedsList() {
        #expect(NeedsCall.unknown("Not available on a server"))
        #expect(NeedsCall.unknown("The fake machine has no answer for needs:list"))
        #expect(!NeedsCall.unknown("Not connected to the server"))
    }

    /// MOB-196: `-NodusDevMachine` more than once, for a Mac and a server.
    @Test func severalDevMachines() {
        let arguments = [
            "Nodus", "-NodusDevMachine", "http://127.0.0.1:1", "-NodusDevMachine", "http://127.0.0.1:2",
            "-NodusDevToken", "t",
        ]
        #expect(
            DevMachine.all(arguments: arguments) == [
                DevMachine(url: "http://127.0.0.1:1", token: "t"), DevMachine(url: "http://127.0.0.1:2", token: "t"),
            ])
        #expect(DevMachine.all(arguments: ["Nodus"]).isEmpty)
    }

    /// MOB-102: a snapshot keeps what needed you and the boards read, and
    /// one from before them still reads.
    @Test func snapshotsKeepNeedsAndBoards() throws {
        let store = store()
        defer { store.forgetEverything() }
        let needs = try fixture("answers/needs/list.json", as: [Need].self)
        let board = try fixture("answers/board/load/p-shop.json", as: BoardSnapshot.self)
        let snapshot = Snapshot(
            hello: nil, projects: [board.project], stats: [:], needs: needs, boards: ["p-shop": board],
            savedAt: Date(timeIntervalSince1970: 1_700_000_000))
        store.keep(snapshot, for: "http://studio")
        #expect(store.snapshot(for: "http://studio") == snapshot)

        let older = #"{"projects":[],"stats":{},"savedAt":1700000000}"#
        let read = try JSONDecoder.store.decode(Snapshot.self, from: Data(older.utf8))
        #expect(read.needs == nil)
        #expect(read.boards == nil)
        #expect(read.rails == nil)
    }

    /// MOB-102, MOB-112: a snapshot keeps the rails read, so an away
    /// machine's Rails tab shows them as they last were.
    @Test func snapshotsKeepRails() throws {
        let store = store()
        defer { store.forgetEverything() }
        let rails = try fixture("rails-glance.json", as: [RailGlance].self)
        let snapshot = Snapshot(
            hello: nil, projects: [], stats: [:], needs: nil, rails: ["p-shop": rails],
            savedAt: Date(timeIntervalSince1970: 1_700_000_000))
        store.keep(snapshot, for: "http://studio")
        #expect(store.snapshot(for: "http://studio")?.rails?["p-shop"] == rails)
    }

    /// MOB-185: only a server whose hello doesn't list `rails` has none; a
    /// Mac, or a machine not heard from yet, has them.
    @Test func whichMachinesHaveNoRails() throws {
        let hello = { (kind: String, features: String) in
            try JSONDecoder().decode(
                Hello.self,
                from: Data(
                    #"{"name":"Box","kind":"\#(kind)","version":"1.0.0","protocol":1,"needsSetup":false,"features":\#(features)}"#
                        .utf8))
        }
        #expect(RailsTab.noRails(try hello("server", #"["coordinators"]"#)))
        #expect(!RailsTab.noRails(try hello("server", #"["rails","coordinators"]"#)))
        #expect(!RailsTab.noRails(try hello("mac", "[]")))
        #expect(!RailsTab.noRails(nil))
        let older = try JSONDecoder().decode(
            Hello.self, from: Data(#"{"name":"Old","version":"0.9.0","protocol":1,"needsSetup":false}"#.utf8))
        #expect(RailsTab.noRails(older))
    }
}
