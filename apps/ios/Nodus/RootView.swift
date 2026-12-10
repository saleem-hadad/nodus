import NodusKit
import SwiftUI

/// The app's one window (27 MOB-103, MOB-210): the home or the sidebar,
/// then What needs you or a project's tabs, then the detail. On an iPhone,
/// or an iPad too narrow for columns (MOB-211), they stack: the home is
/// What needs you, Working now and the projects by machine, and a project
/// opens over it. On an iPad they sit side by side, with What needs you
/// picked at first.
struct RootView: View {
    @Environment(Machines.self) private var machines
    @Environment(Pairing.self) private var pairing
    @Environment(\.horizontalSizeClass) private var width
    @State private var route: Route?
    @State private var columns = NavigationSplitViewVisibility.all
    @State private var settings = false

    var body: some View {
        @Bindable var pairing = pairing
        NavigationSplitView(columnVisibility: $columns) {
            Sidebar(stacked: width != .regular, route: $route, settings: $settings)
        } content: {
            switch route {
            case .project(let ref):
                if let machine = machines.machine(ref.machine), let project = machine.project(ref.project) {
                    ProjectView(project: project, machine: machine)
                        .id(ref)
                } else {
                    NothingPicked()
                }
            case .needs, nil:
                if width == .regular {
                    NeedsList(route: $route)
                } else {
                    NothingPicked()
                }
            }
        } detail: {
            Group {
                if case .project(let ref) = route, let machine = machines.machine(ref.machine),
                    let project = machine.project(ref.project)
                {
                    ProjectSummary(project: project, machine: machine)
                } else {
                    NothingPicked()
                }
            }
            .toolbar {
                if width == .regular {
                    HomeButtons(settings: $settings)
                }
            }
        }
        .navigationSplitViewStyle(.balanced)
        .tint(Theme.accent.color)
        .onAppear { fit(width) }
        .onChange(of: width) { fit(width) }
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

    /// Side by side, What needs you is picked when nothing else is; stacked,
    /// the home holds it, so nothing is.
    private func fit(_ width: UserInterfaceSizeClass?) {
        if width == .regular, route == nil {
            route = .needs
        } else if width == .compact, route == .needs {
            route = nil
        }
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
