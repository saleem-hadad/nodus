import Foundation
import NodusKit
import Security
import Testing

@testable import Nodus

@Suite("Pairing and the machines kept")
struct PairingTests {
    /// A store of its own in a temporary folder, with Keychain items of its
    /// own, gone after the test.
    private func store() -> MachineStore {
        let id = UUID().uuidString
        return MachineStore(
            folder: FileManager.default.temporaryDirectory.appending(path: "nodus-tests-\(id)"),
            service: "dev.saleem.nodus.ios.tests.\(id)")
    }

    /// MOB-018, MOB-019: the list in a file, each token in the Keychain,
    /// readable after the first unlock and on this device only, and never
    /// in the file.
    @Test func tokensGoInTheKeychainAndTheListInAFile() throws {
        let store = store()
        defer { store.forgetEverything() }
        // Whole seconds, as the file keeps them.
        let at = { (seconds: Double) in Date(timeIntervalSince1970: 1_700_000_000 + seconds) }
        let mac = SavedMachine(url: "http://100.64.0.2:7421", name: "Studio", kind: .mac, pairedAt: at(100))
        let box = SavedMachine(
            url: "http://100.64.0.9:7420", name: "Box", kind: .server, pairedAt: at(200), lastSeen: at(0))
        store.keep(token: "t-mac", for: mac.url)
        store.keep(token: "t-box", for: box.url)
        store.save([mac, box])

        let kept = store.machines()
        #expect(kept.map(\.0) == [mac, box])
        #expect(kept.map(\.token) == ["t-mac", "t-box"])
        #expect(store.tokenAccessibility(for: mac.url) == kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String)

        let file = try String(contentsOf: store.folder.appending(path: "machines.json"), encoding: .utf8)
        #expect(!file.contains("t-mac") && !file.contains("t-box"))

        // Pairing again replaces the token (MOB-020).
        store.keep(token: "t-mac-2", for: mac.url)
        #expect(store.token(for: mac.url) == "t-mac-2")

        // A machine whose token is gone, as after a restore, pairs again.
        store.forgetToken(for: box.url)
        #expect(store.machines().map(\.0.url) == [mac.url])
    }

    /// MOB-102: a machine's last snapshot, on disk, by its URL.
    @Test func snapshotsAreKeptByMachine() throws {
        let store = store()
        defer { store.forgetEverything() }
        let fixtures = repository.appending(path: "apps/ios/Fixtures/answers/projects")
        let projects = try JSONDecoder().decode(
            [Project].self, from: Data(contentsOf: fixtures.appending(path: "list.json")))
        let stats = try JSONDecoder().decode(
            [String: ProjectStats].self, from: Data(contentsOf: fixtures.appending(path: "stats.json")))
        let snapshot = Snapshot(
            hello: nil, projects: projects, stats: stats, savedAt: Date(timeIntervalSince1970: 1_700_000_000))
        store.keep(snapshot, for: "http://127.0.0.1:7420")
        #expect(store.snapshot(for: "http://127.0.0.1:7420") == snapshot)
        #expect(store.snapshot(for: "http://127.0.0.1:7421") == nil)
        store.forgetSnapshot(for: "http://127.0.0.1:7420")
        #expect(store.snapshot(for: "http://127.0.0.1:7420") == nil)
    }

    @Test func forgettingEverythingLeavesNothing() {
        let store = store()
        store.keep(token: "t", for: "http://a:7420")
        store.save([SavedMachine(url: "http://a:7420", name: "A", kind: .server, pairedAt: .now)])
        store.forgetEverything()
        #expect(store.machines().isEmpty)
        #expect(store.token(for: "http://a:7420") == nil)
    }

    /// MOB-111, MOB-112: how an away machine reads.
    @Test func awayWords() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try #require(TimeZone(identifier: "UTC"))
        let locale = Locale(identifier: "en_GB")
        let now = try #require(calendar.date(from: DateComponents(year: 2026, month: 12, day: 10, hour: 18)))
        let at = { (day: Int, hour: Int, minute: Int) in
            calendar.date(from: DateComponents(year: 2026, month: 12, day: day, hour: hour, minute: minute))!
        }
        #expect(Away.time(at(10, 14, 2), now: now, calendar: calendar, locale: locale) == "14:02")
        #expect(Away.time(at(9, 14, 2), now: now, calendar: calendar, locale: locale) == "Yesterday 14:02")
        #expect(Away.time(at(3, 9, 30), now: now, calendar: calendar, locale: locale) == "3 Dec 9:30")

        #expect(Away.header(kind: .mac, lastSeen: nil) == "Asleep")
        #expect(Away.header(kind: .server, lastSeen: nil) == "Can’t be reached")
        #expect(Away.header(kind: .mac, lastSeen: .now).hasPrefix("Asleep · last seen "))
        #expect(Away.header(kind: .server, lastSeen: .now).hasPrefix("Can’t be reached · last seen "))
        #expect(Away.readOnly(lastSeen: .now).hasPrefix("Read-only · last seen "))
    }

    /// MOB-011, MOB-015: a link's machines, the Mac first, each pairing; a
    /// link that isn't one, or is newer, says so.
    @MainActor
    @Test func aRunListsTheLinksMachines() throws {
        let run = PairingRun(
            link: link(
                #"{"v":1,"mac":{"url":"http://100.64.0.2:7421","name":"Studio","code":"c1"},"servers":[{"url":"http://100.64.0.9:7420","name":"Box","code":"c2"}]}"#
            ), deviceName: "iPhone", platform: .iphone)
        #expect(run.problem == nil)
        #expect(run.targets.map(\.name) == ["Studio", "Box"])
        #expect(run.targets.map(\.mac) == [true, false])
        #expect(run.targets.map(\.words) == ["Pairing…", "Pairing…"])
        #expect(run.busy && !run.anyPaired && !run.nothingReachable)

        let newer = PairingRun(link: link(#"{"v":2,"mac":null,"servers":[]}"#), deviceName: "iPhone", platform: .iphone)
        #expect(newer.problem == "This code is from a newer Nodus. Update the app.")
        let nothing = PairingRun(link: link(#"{"v":1,"mac":null,"servers":[]}"#), deviceName: "iPhone", platform: .iphone)
        #expect(nothing.problem == "There’s nothing to pair with in this code.")
        let wrong = PairingRun(link: "https://example.com", deviceName: "iPhone", platform: .iphone)
        #expect(wrong.problem == "That isn’t a Nodus pairing code.")
        #expect(!wrong.nothingReachable)
    }

    /// MOB-017: a machine that doesn't answer reads as unreachable, and when
    /// none answers, the run says so.
    @MainActor
    @Test func nothingAnsweringIsNothingReachable() async throws {
        let run = PairingRun(
            link: link(#"{"v":1,"mac":{"url":"http://127.0.0.1:9","name":"Studio","code":"c1"},"servers":[]}"#),
            deviceName: "iPhone", platform: .iphone)
        let store = store()
        defer { store.forgetEverything() }
        await run.run(into: Machines(store: store, dev: nil))
        #expect(run.targets.map(\.words) == ["Can’t reach Studio"])
        #expect(run.nothingReachable)
    }
}

/// A pairing link holding `json`, as the Mac writes one: base64url,
/// unpadded (MOB-011).
func link(_ json: String) -> String {
    "nodus://pair#"
        + Data(json.utf8).base64EncodedString()
        .replacingOccurrences(of: "+", with: "-")
        .replacingOccurrences(of: "/", with: "_")
        .replacingOccurrences(of: "=", with: "")
}
