import NodusKit
import SwiftUI

/// A project on one of the machines: what the list selects.
struct ProjectRef: Hashable {
    var machine: MachineModel.ID
    var project: Project.ID
}

/// The projects, a group per machine (27 MOB-110): each machine named, with
/// `Mac` or `Server`, then each project's colour, name and counts.
struct ProjectsList: View {
    @Environment(Machines.self) private var machines
    @Binding var selection: ProjectRef?

    var body: some View {
        List(selection: $selection) {
            ForEach(machines.all) { machine in
                MachineSection(machine: machine)
            }
        }
        // The same cards on an iPad's sidebar as on an iPhone.
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Theme.window)
        .overlay {
            if machines.all.isEmpty {
                NoMachines()
            }
        }
        .refreshable { await machines.refresh() }
        .navigationTitle("Projects")
    }
}

/// One machine's group.
struct MachineSection: View {
    let machine: MachineModel

    var body: some View {
        Section {
            if let projects = machine.projects {
                ForEach(machine.listed) { project in
                    ProjectRow(project: project, stats: machine.stats[project.id])
                        .tag(ProjectRef(machine: machine.id, project: project.id))
                }
                if projects.isEmpty {
                    Note("No projects yet")
                }
            } else if let state = ConnectionWords(machine) {
                Note(state.text, busy: state.busy)
            }
            if machine.projects != nil, let problem = machine.problem {
                Note(problem)
            }
        } header: {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(machine.name)
                    .font(.headline)
                    .foregroundStyle(Theme.text)
                Text(machine.hello?.kind == .mac ? "Mac" : "Server")
                    .foregroundStyle(Theme.text3)
                Spacer(minLength: 8)
                if machine.projects != nil, let state = ConnectionWords(machine) {
                    Text(state.text)
                        .font(.footnote)
                        .foregroundStyle(Theme.text3)
                        .lineLimit(1)
                }
            }
            .textCase(nil)
        }
        .listRowBackground(Theme.elevated.color)
    }
}

/// How a machine that isn't connected reads, as the Mac's Settings words it
/// (`status_text`), or nil when it's connected.
struct ConnectionWords {
    var text: String
    var busy = false

    @MainActor init?(_ machine: MachineModel) {
        switch machine.status.state {
        case .connected:
            if machine.projects == nil {
                self.init(text: "Loading…", busy: true)
            } else {
                return nil
            }
        case .connecting:
            self.init(text: "Connecting…", busy: true)
        case .offline:
            self.init(text: machine.status.error.map { "Offline: \($0)" } ?? "Offline")
        case .protocolMismatch:
            self.init(text: "It runs another version of Nodus")
        }
    }

    init(text: String, busy: Bool = false) {
        self.text = text
        self.busy = busy
    }
}

/// A project: its colour, its name, and how many of its sessions work and
/// wait.
struct ProjectRow: View {
    let project: Project
    let stats: ProjectStats?

    var body: some View {
        HStack(spacing: 12) {
            Circle()
                .fill(Theme.folder(project.color))
                .frame(width: 10, height: 10)
            VStack(alignment: .leading, spacing: 2) {
                Text(project.name)
                    .foregroundStyle(Theme.text)
                if let stats {
                    Text(ProjectOrder.counts(stats))
                        .font(.subheadline)
                        .foregroundStyle(Theme.text2)
                }
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("project-\(project.id)")
    }
}

/// A quiet line in a machine's group, for what stands in for its projects.
private struct Note: View {
    let text: String
    var busy = false

    init(_ text: String, busy: Bool = false) {
        self.text = text
        self.busy = busy
    }

    var body: some View {
        HStack(spacing: 8) {
            if busy {
                ProgressView().controlSize(.small)
            }
            Text(text).foregroundStyle(Theme.text2)
        }
    }
}

/// No machine yet: the app's mark, and where pairing starts.
struct NoMachines: View {
    var body: some View {
        VStack(spacing: 12) {
            Sparkle(size: 28)
            Text("No machines yet")
                .font(.headline)
                .foregroundStyle(Theme.text)
            Text("Pair this phone in Nodus on your Mac: Settings → Phones.")
                .font(.subheadline)
                .foregroundStyle(Theme.text2)
                .multilineTextAlignment(.center)
        }
        .padding(32)
    }
}
