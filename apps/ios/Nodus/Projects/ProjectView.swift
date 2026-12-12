import NodusKit
import SwiftUI

/// A project's tabs (27 MOB-115).
enum ProjectTab: String, CaseIterable, Identifiable {
    case sessions = "Sessions"
    case rails = "Rails"
    case board = "Board"

    var id: Self { self }
}

/// A project (MOB-115): its name, with its machine under it, and its tabs.
/// Sessions lists its Claude cards (MOB-116), Rails its rails (MOB-180),
/// Board its board (MOB-200). On an iPad the board fills the detail
/// column, and its sessions stay listed here (MOB-210). An away machine's
/// opens from its snapshot, read-only (MOB-112).
struct ProjectView: View {
    let project: Project
    let machine: MachineModel
    /// The session whose chat is open beside, or over, the project.
    @Binding var chat: ChatRef?
    @Binding var tab: ProjectTab
    /// The board is drawn in the detail column, beside this.
    var boardBeside = false
    @Environment(Calls.self) private var calls

    var body: some View {
        Group {
            switch tab {
            case .sessions:
                SessionsList(project: project, machine: machine, chat: $chat)
            case .rails:
                RailsList(project: project, machine: machine)
            case .board:
                if boardBeside {
                    SessionsList(project: project, machine: machine, chat: $chat)
                } else {
                    BoardTab(project: project, machine: machine)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.window)
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing: 0) {
                if machine.readOnly {
                    ReadOnlyBar(lastSeen: machine.lastSeen)
                }
                ProjectCallBar(project: project, machine: machine)
                Picker("Show", selection: $tab) {
                    ForEach(ProjectTab.allCases) { tab in
                        Text(tab.rawValue).tag(tab)
                    }
                }
                .pickerStyle(.segmented)
                .padding(.horizontal, 16)
                .padding(.vertical, 8)
                .accessibilityIdentifier("project-tabs")
            }
            .background(Theme.window)
        }
        .navigationTitle(project.name)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) {
                VStack(spacing: 0) {
                    Text(project.name)
                        .font(.headline)
                        .foregroundStyle(Theme.text)
                    Text(machine.name)
                        .font(.caption)
                        .foregroundStyle(Theme.text2)
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("project-title")
            }
            // A call nobody's in yet is started from here; one with people in
            // it has its bar (MOB-241).
            if Calls.has(machine), machine.calls[project.id]?.people.isEmpty ?? true,
                !calls.isIn(project.id, on: machine), calls.problem(for: project.id, on: machine) == nil
            {
                ToolbarItem(placement: .primaryAction) {
                    Button {
                        Task { await calls.join(project, on: machine) }
                    } label: {
                        Label("Join the call", systemImage: "phone")
                    }
                    .disabled(machine.readOnly)
                    .accessibilityIdentifier("call-start")
                }
            }
        }
    }
}

/// The Sessions tab (MOB-116): the project's Claude cards, the most
/// recently active first, each with its status dot, its title and its last
/// line, kept up by the machine's events (MOB-208). Tapping one opens its
/// chat (MOB-120). Pulling down asks again (MOB-117).
struct SessionsList: View {
    let project: Project
    let machine: MachineModel
    @Binding var chat: ChatRef?

    var body: some View {
        List(selection: $chat) {
            Section {
                if let sessions = machine.sessions(of: project.id) {
                    if sessions.isEmpty {
                        Text("No sessions yet")
                            .foregroundStyle(Theme.text2)
                    }
                    ForEach(sessions) { card in
                        SessionRow(card: card)
                            .tag(ChatRef(machine: machine.id, project: project.id, session: card.sessionId))
                    }
                } else if machine.readOnly {
                    Text("Its sessions weren’t read before \(machine.name) went away.")
                        .foregroundStyle(Theme.text2)
                } else {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text("Loading…").foregroundStyle(Theme.text2)
                    }
                }
            }
            .listRowBackground(Theme.elevated.color)
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .task(id: "\(project.id) \(machine.readOnly)") {
            if !machine.readOnly {
                await machine.readBoard(project.id)
            }
        }
        .refreshable {
            await machine.refresh()
            await machine.readBoard(project.id)
        }
    }
}

/// A session: its status dot, as the board's (CARD-011), its title and its
/// last line.
struct SessionRow: View {
    let card: SessionCard

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            StatusDot(status: card.status)
                .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
            VStack(alignment: .leading, spacing: 2) {
                Text(card.cardTitle)
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                if let line = card.lastLine {
                    Text(line)
                        .font(.subheadline)
                        .foregroundStyle(Theme.text2)
                        .lineLimit(2)
                }
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("session-\(card.sessionId)")
    }
}

/// A session's status as the board colours it: working, waiting on you, or
/// done.
struct StatusDot: View {
    let status: SessionStatus

    var body: some View {
        Circle()
            .fill(color)
            .frame(width: 10, height: 10)
            .accessibilityLabel(label)
    }

    private var color: ThemeColor {
        switch status {
        case .working: Theme.working
        case .waiting: Theme.waiting
        default: Theme.done
        }
    }

    private var label: String {
        switch status {
        case .working: "Working"
        case .waiting: "Waiting on you"
        default: "Done"
        }
    }
}

/// A tab that comes in a later slice: what it is, quietly.
struct NotYet: View {
    let systemImage: String
    let title: String
    let text: String
    let id: String

    var body: some View {
        VStack(spacing: 10) {
            Image(systemName: systemImage)
                .font(.system(size: 28, weight: .regular))
                .foregroundStyle(Theme.text3)
            Text(title)
                .font(.headline)
                .foregroundStyle(Theme.text)
            Text(text)
                .font(.subheadline)
                .foregroundStyle(Theme.text2)
                .multilineTextAlignment(.center)
        }
        .padding(32)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(id)
    }
}

/// A project in the iPad's detail, before one of its sessions is picked:
/// its colour, name, machine and counts.
struct ProjectSummary: View {
    let project: Project
    let machine: MachineModel

    var body: some View {
        VStack(spacing: 8) {
            Circle()
                .fill(Theme.folder(project.color))
                .frame(width: 14, height: 14)
            Text(project.name)
                .font(.title3.weight(.semibold))
                .foregroundStyle(Theme.text)
            Text(machine.name)
                .foregroundStyle(Theme.text2)
            if let stats = machine.stats[project.id] {
                Text(ProjectOrder.counts(stats))
                    .font(.subheadline)
                    .foregroundStyle(Theme.text3)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.window)
    }
}
