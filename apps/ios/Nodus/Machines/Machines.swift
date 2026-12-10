import Foundation
import NodusKit
import Observation

/// The board machines the app talks to (27 MOB-101). For now that's the
/// one a debug build is given at launch (MOB-196); pairing adds the rest.
@MainActor @Observable
final class Machines {
    private(set) var all: [MachineModel]

    init(dev: DevMachine?) {
        all = dev.map { [MachineModel(url: $0.url, token: $0.token)] } ?? []
    }

    func machine(_ id: MachineModel.ID) -> MachineModel? {
        all.first { $0.id == id }
    }

    /// Asks every machine again at once (MOB-117).
    func refresh() async {
        await withTaskGroup(of: Void.self) { group in
            for machine in all {
                group.addTask { await machine.refresh() }
            }
        }
    }
}

/// One board machine, a Mac or a server, kept connected, with what it last
/// said: its hello, its projects and their counts.
@MainActor @Observable
final class MachineModel: Identifiable {
    nonisolated let id: String
    private(set) var status: MachineStatus
    private(set) var hello: Hello?
    /// Its projects as it lists them, archived ones too; nil until it has
    /// answered.
    private(set) var projects: [Project]?
    private(set) var stats: [String: ProjectStats] = [:]
    /// Why the last ask failed, until one works.
    private(set) var problem: String?

    nonisolated private let connection: MachineConnection

    init(url: String, token: String) {
        id = url
        connection = MachineConnection(url: url, token: token)
        status = connection.status
        hello = connection.hello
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

    /// Its name, or its address until it has said hello.
    var name: String {
        hello?.name ?? URL(string: id)?.host(percentEncoded: false) ?? id
    }

    /// The projects to list: not archived, in the order the Mac's grid
    /// has them.
    var listed: [Project] {
        ProjectOrder.listed(projects ?? [])
    }

    /// Asks for the projects and their counts again, and watches them all
    /// (MOB-101), so their sessions' status comes as it changes.
    func refresh() async {
        do {
            async let projects = connection.call("projects:list", as: [Project].self)
            async let stats = connection.call("projects:stats", as: [String: ProjectStats].self)
            let (listed, counted) = try await (projects, stats)
            self.projects = listed
            self.stats = counted
            problem = nil
            connection.watch(listed.map(\.id))
        } catch {
            problem = Self.why(error)
        }
    }

    private func refreshStats() async {
        if let counted = try? await connection.call("projects:stats", as: [String: ProjectStats].self) {
            stats = counted
        }
    }

    private func hear(_ update: MachineUpdate) {
        switch update {
        case .status(let status):
            let connected = status.state == .connected && self.status.state != .connected
            self.status = status
            hello = connection.hello ?? hello
            if connected {
                Task { await refresh() }
            }
        case .event(.projectsChanged):
            Task { await refresh() }
        case .event(.status):
            Task { await refreshStats() }
        case .event, .notice:
            break
        }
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
