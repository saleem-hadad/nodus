import NodusKit
import SwiftUI

/// The app's one window: the projects by machine, then the project picked.
/// On iPhone the two stack; on iPad they sit side by side.
struct RootView: View {
    @Environment(Machines.self) private var machines
    @State private var selection: ProjectRef?
    @State private var columns = NavigationSplitViewVisibility.all

    var body: some View {
        NavigationSplitView(columnVisibility: $columns) {
            ProjectsList(selection: $selection)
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
    }
}

/// A project (27 MOB-115): its name, with its machine under it. Its
/// sessions, rails and board come in later slices.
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
        .navigationTitle(project.name)
        .navigationBarTitleDisplayMode(.inline)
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
