import Foundation
import NodusKit
import Observation

/// The board machines the app talks to (27 MOB-101): each one the phone
/// paired with (MOB-010…), kept between launches, and the one a debug build
/// is given at launch (MOB-196).
@MainActor @Observable
final class Machines {
    private(set) var all: [MachineModel] = []
    private let store: MachineStore

    init(store: MachineStore = .app, dev: DevMachine?) {
        self.store = store
        if let dev {
            let saved = SavedMachine(
                url: dev.url, name: URL(string: dev.url)?.host(percentEncoded: false) ?? dev.url, kind: .server,
                pairedAt: .now)
            all.append(MachineModel(saved: saved, token: dev.token, paired: false, store: store))
        }
        for (saved, token) in store.machines() where !all.contains(where: { $0.id == saved.url }) {
            all.append(model(saved, token: token))
        }
    }

    func machine(_ id: MachineModel.ID) -> MachineModel? {
        all.first { $0.id == id }
    }

    /// The machines the phone paired with, not a debug build's.
    var paired: [MachineModel] {
        all.filter(\.paired)
    }

    /// Every machine can't be reached: most likely, Tailscale is off on
    /// this phone.
    var allAway: Bool {
        !all.isEmpty && all.allSatisfy(\.away)
    }

    /// Asks every machine again at once (MOB-117).
    func refresh() async {
        await withTaskGroup(of: Void.self) { group in
            for machine in all {
                group.addTask { await machine.refresh() }
            }
        }
    }

    /// Keeps a machine the phone just paired with (MOB-014), with its new
    /// token in the Keychain (MOB-018). One it already had, by its URL,
    /// takes the new token. On a server, the old device is revoked first,
    /// with its own token, so it doesn't linger in Devices (MOB-020).
    func pair(url: String, name: String, kind: MachineKind, token: String) async {
        let saved = SavedMachine(url: url, name: name, kind: kind, pairedAt: .now)
        if let old = machine(url) {
            if old.kind == .server {
                await old.revokeThisDevice()
            }
            old.close()
        }
        store.keep(token: token, for: url)
        let fresh = model(saved, token: token)
        if let at = all.firstIndex(where: { $0.id == url }) {
            all[at] = fresh
        } else {
            all.append(fresh)
        }
        saveList()
    }

    /// Forgets a machine and its token on this phone (MOB-019). A server it
    /// can reach revokes this device first. A Mac's phones are removed in
    /// its own Settings → Phones (MOB-056).
    func remove(_ machine: MachineModel) async {
        if machine.kind == .server {
            await machine.revokeThisDevice()
        }
        machine.close()
        all.removeAll { $0 === machine }
        if machine.paired {
            store.forgetToken(for: machine.id)
        }
        store.forgetSnapshot(for: machine.id)
        saveList()
    }

    private func model(_ saved: SavedMachine, token: String) -> MachineModel {
        let model = MachineModel(saved: saved, token: token, paired: true, store: store)
        model.changed = { [weak self] in self?.saveList() }
        return model
    }

    private func saveList() {
        store.save(paired.map(\.saved))
    }
}

/// One board machine, a Mac or a server, kept connected, with what it last
/// said: its hello, its projects and their counts. A machine it can't reach
/// shows what it said last, from its snapshot (MOB-102, MOB-111).
@MainActor @Observable
final class MachineModel: Identifiable {
    nonisolated let id: String
    /// Kept between launches: a machine the phone paired with, not a debug
    /// build's.
    let paired: Bool
    private(set) var saved: SavedMachine
    private(set) var status: MachineStatus
    private(set) var hello: Hello?
    /// Its projects as it lists them, archived ones too; nil until it has
    /// answered, or a snapshot has.
    private(set) var projects: [Project]?
    private(set) var stats: [String: ProjectStats] = [:]
    /// Why the last ask failed, until one works.
    private(set) var problem: String?
    /// What it shows came from its last snapshot, not from it.
    private(set) var fromSnapshot = false
    /// Its name, kind or last seen changed, so the list is saved again.
    @ObservationIgnored var changed: (() -> Void)?

    nonisolated private let connection: MachineConnection
    private let store: MachineStore

    init(saved: SavedMachine, token: String, paired: Bool, store: MachineStore) {
        id = saved.url
        self.saved = saved
        self.paired = paired
        self.store = store
        connection = MachineConnection(url: saved.url, token: token)
        status = connection.status
        hello = connection.hello
        if let snapshot = store.snapshot(for: saved.url) {
            projects = snapshot.projects
            stats = snapshot.stats
            hello = hello ?? snapshot.hello
            fromSnapshot = true
        }
        let updates = connection.updates
        Task { [weak self] in
            for await update in updates {
                self?.hear(update)
            }
        }
    }

    deinit {
        connection.close()
    }

    /// Its name, as its hello says it or as the link named it.
    var name: String {
        hello?.name ?? saved.name
    }

    /// `Mac` or `Server`: from its hello, or from where the link put it.
    var kind: MachineKind {
        hello?.kind ?? saved.kind
    }

    var lastSeen: Date? {
        saved.lastSeen
    }

    /// It can't be reached (MOB-111): asleep, off, or out of the phone's
    /// tailnet. A machine that turned the token down isn't away: the phone
    /// was removed there.
    var away: Bool {
        status.state == .offline && !status.tokenRefused
    }

    /// Nothing that changes anything is offered (MOB-112): it isn't
    /// connected, so what shows is its snapshot.
    var readOnly: Bool {
        status.state != .connected
    }

    /// The projects to list: not archived, in the order the Mac's grid
    /// has them.
    var listed: [Project] {
        ProjectOrder.listed(projects ?? [])
    }

    /// Asks for the projects and their counts again, and watches them all
    /// (MOB-101), so their sessions' status comes as it changes. What it
    /// answers is the machine's snapshot from now on.
    func refresh() async {
        do {
            async let projects = connection.call("projects:list", as: [Project].self)
            async let stats = connection.call("projects:stats", as: [String: ProjectStats].self)
            let (listed, counted) = try await (projects, stats)
            self.projects = listed
            self.stats = counted
            problem = nil
            fromSnapshot = false
            connection.watch(listed.map(\.id))
            store.keep(Snapshot(hello: hello, projects: listed, stats: counted, savedAt: .now), for: id)
            seen()
        } catch {
            // A snapshot stands in for a machine that can't answer.
            if !fromSnapshot {
                problem = Self.why(error)
            }
        }
    }

    /// Revokes this phone's device on a server it can reach (MOB-019,
    /// MOB-020): the one `devices:list` marks `current`. One it can't
    /// reach is only forgotten.
    func revokeThisDevice() async {
        guard status.state == .connected,
            let devices = try? await connection.call("devices:list", as: [ThisDevice.Listed].self),
            let mine = devices.first(where: { $0.current == true })
        else { return }
        _ = try? await connection.call("devices:revoke", ["id": mine.id], as: NoAnswer.self)
    }

    /// Stops talking to it, at once.
    func close() {
        connection.close()
    }

    private func refreshStats() async {
        if let counted = try? await connection.call("projects:stats", as: [String: ProjectStats].self) {
            stats = counted
        }
    }

    private func hear(_ update: MachineUpdate) {
        switch update {
        case .status(let status):
            let was = self.status.state
            self.status = status
            hello = connection.hello ?? hello
            if let hello, hello.name != saved.name || hello.kind != saved.kind {
                saved.name = hello.name
                saved.kind = hello.kind
                changed?()
            }
            if status.state == .connected, was != .connected {
                seen()
                Task { await refresh() }
            } else if was == .connected {
                // The moment it went is when it was last seen.
                seen()
            }
        case .event(.projectsChanged):
            Task { await refresh() }
        case .event(.status):
            Task { await refreshStats() }
        case .event, .notice:
            break
        }
    }

    private func seen() {
        saved.lastSeen = .now
        changed?()
    }

    /// What to show for a failed call: the machine's own words.
    nonisolated static func why(_ error: any Error) -> String {
        switch error {
        case MachineError.Call(_, let message), MachineError.BadArguments(let message):
            message
        default:
            error.localizedDescription
        }
    }
}

/// An answer the app doesn't read, such as `devices:revoke`'s null.
struct NoAnswer: Decodable {
    init(from decoder: any Decoder) throws {}
}

/// How the Mac's projects grid orders projects (`sort_projects` in
/// crates/nodus-ui/src/state.rs): the most recently opened first, then the
/// newest. The phone leaves archived ones out.
enum ProjectOrder {
    static func listed(_ projects: [Project]) -> [Project] {
        projects
            .filter { $0.archived != true }
            .sorted { a, b in
                let opened = (b.openedAt ?? 0) - (a.openedAt ?? 0)
                return (opened != 0 ? opened : b.createdAt - a.createdAt) < 0
            }
    }

    /// `<n> working · <n> waiting` (MOB-110).
    static func counts(_ stats: ProjectStats) -> String {
        "\(stats.working) working · \(stats.waiting) waiting"
    }
}
