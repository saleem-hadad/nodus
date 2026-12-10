import NodusKit
import SwiftUI

/// The app's one window: the projects by machine, then the project picked.
/// On iPhone the two stack; on iPad they sit side by side.
struct RootView: View {
    @Environment(Machines.self) private var machines
    @Environment(Pairing.self) private var pairing
    @State private var selection: ProjectRef?
    @State private var columns = NavigationSplitViewVisibility.all
    @State private var settings = false

    var body: some View {
        @Bindable var pairing = pairing
        NavigationSplitView(columnVisibility: $columns) {
            ProjectsList(selection: $selection)
                .toolbar {
                    ToolbarItem(placement: .topBarTrailing) {
                        Button("Settings", systemImage: "gearshape") { settings = true }
                            .accessibilityIdentifier("settings")
                    }
                }
        } detail: {
            if let selection, let machine = machines.machine(selection.machine),
                let project = machine.projects?.first(where: { $0.id == selection.project })
            {
                ProjectView(project: project, machine: machine)
            } else {
                NothingPicked()
            }
        }
        .navigationSplitViewStyle(.balanced)
        .tint(Theme.accent.color)
        .sheet(isPresented: $settings) {
            SettingsView()
        }
        // Settings shows pairing over itself while it's up.
        .background {
            Color.clear.sheet(item: settings ? .constant(nil) : $pairing.sheet) { start in
                PairSheet(start: start)
            }
        }
    }
}

/// A project (27 MOB-115): its name, with its machine under it. Its
/// sessions, rails and board come in later slices. An away machine's opens
/// from its snapshot, read-only (MOB-112).
struct ProjectView: View {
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
        .safeAreaInset(edge: .top) {
            if machine.readOnly {
                ReadOnlyBar(lastSeen: machine.lastSeen)
            }
        }
        .navigationTitle(project.name)
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// `Read-only · last seen 14:02` (MOB-112), over what an away machine
/// showed last.
struct ReadOnlyBar: View {
    let lastSeen: Date?

    var body: some View {
        Text(Away.readOnly(lastSeen: lastSeen))
            .font(.footnote.weight(.medium))
            .foregroundStyle(Theme.text2)
            .frame(maxWidth: .infinity)
            .padding(.vertical, 8)
            .background(Theme.elevated)
            .overlay(alignment: .bottom) {
                Rectangle().fill(Theme.border).frame(height: 0.5)
            }
            .accessibilityIdentifier("read-only")
    }
}

/// The iPad's detail before a project is picked: the app's mark, still.
struct NothingPicked: View {
    var body: some View {
        VStack(spacing: 12) {
            Sparkle(size: 28)
            Text("Pick a project")
                .foregroundStyle(Theme.text2)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.window)
    }
}
