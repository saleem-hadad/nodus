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
            if machines.allAway {
                Section {
                    TurnOnTailscale()
                }
                .listRowBackground(Theme.elevated.color)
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
                        // As they last were, dimmed, while it's away (MOB-111).
                        .opacity(machine.away ? 0.5 : 1)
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
            // Its state beside its name, or under it where that doesn't fit,
            // as in an iPad's sidebar: when it was last seen is the point.
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    title
                    Spacer(minLength: 8)
                    state
                }
                VStack(alignment: .leading, spacing: 2) {
                    title
                    state
                }
            }
            .textCase(nil)
        }
        .listRowBackground(Theme.elevated.color)
    }

    private var title: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(machine.name)
                .font(.headline)
                .foregroundStyle(Theme.text)
            Text(machine.kind == .mac ? "Mac" : "Server")
                .foregroundStyle(Theme.text3)
        }
    }

    @ViewBuilder private var state: some View {
        if machine.projects != nil, let state = ConnectionWords(machine) {
            Text(state.text)
                .font(.footnote)
                .foregroundStyle(Theme.text3)
                .lineLimit(1)
                .accessibilityIdentifier("machine-state")
        }
    }
}

/// How a machine that isn't connected reads, or nil when it's connected:
/// away, as MOB-111 words it, or as the Mac's Settings words the rest
/// (`status_text`).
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
        case .offline where machine.status.tokenRefused:
            self.init(text: Away.removed)
        case .offline:
            self.init(text: Away.header(kind: machine.kind, lastSeen: machine.lastSeen))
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

/// No machine yet (MOB-010): the app's mark, where pairing starts, and the
/// ways in: the app's Scan on a phone with a camera, and `Paste Link`.
struct NoMachines: View {
    @Environment(Pairing.self) private var pairing

    var body: some View {
        VStack(spacing: 12) {
            Sparkle(size: 28)
            Text("No machines yet")
                .font(.headline)
                .foregroundStyle(Theme.text)
            Text("Scan the code in Nodus on your Mac: Settings → Phones.")
                .font(.subheadline)
                .foregroundStyle(Theme.text2)
                .multilineTextAlignment(.center)
            VStack(spacing: 8) {
                if Pairing.canScan {
                    Button("Scan Code") { pairing.sheet = .scan }
                        .buttonStyle(.borderedProminent)
                }
                Button("Paste Link") { pairing.sheet = .paste }
                    .buttonStyle(.bordered)
                    .accessibilityIdentifier("paste-link")
            }
            .padding(.top, 8)
        }
        .padding(32)
    }
}
