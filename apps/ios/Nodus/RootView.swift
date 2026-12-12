import NodusKit
import SwiftUI

/// The app's one window (27 MOB-103, MOB-210): the home or the sidebar,
/// then What needs you or a project's tabs, then a session's chat. On an
/// iPhone, or an iPad too narrow for columns (MOB-211), they stack: the
/// home is What needs you, Working now and the projects by machine, a
/// project opens over it, and a chat over that. On an iPad they sit side by
/// side, with What needs you picked at first.
struct RootView: View {
    @Environment(Machines.self) private var machines
    @Environment(Pairing.self) private var pairing
    @Environment(Calls.self) private var calls
    @Environment(\.horizontalSizeClass) private var width
    @State private var route: Route?
    /// The chat in the detail (MOB-120).
    @State private var chat: ChatRef?
    @State private var columns = NavigationSplitViewVisibility.all
    /// The column on top while they stack.
    @State private var compact = NavigationSplitViewColumn.sidebar
    @State private var settings = false
    /// Each project's tab (MOB-115), Sessions at first; its Board fills the
    /// detail on an iPad (MOB-210).
    @State private var tabs: [ProjectRef: ProjectTab] = [:]
    /// The + sheet is up (MOB-160), and its words, kept while it's closed
    /// (MOB-166).
    @State private var starting = false
    @State private var start = StartModel()

    var body: some View {
        @Bindable var pairing = pairing
        // MOB-241: in a call, its bar is over every screen, and the columns'
        // bars sit under it. (A top inset on the columns went over them.)
        VStack(spacing: 0) {
            if let current = calls.current {
                CallBar(current: current)
            }
            NavigationSplitView(columnVisibility: $columns, preferredCompactColumn: $compact) {
                Sidebar(stacked: width != .regular, route: $route, settings: $settings, starting: $starting)
            } content: {
                switch route {
                case .project(let ref):
                    if let machine = machines.machine(ref.machine), let project = machine.project(ref.project) {
                        ProjectView(
                            project: project, machine: machine, chat: $chat, tab: tab(of: ref),
                            boardBeside: width == .regular)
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
                if width == .regular, case .project(let ref) = route, tabs[ref] == .board,
                    let machine = machines.machine(ref.machine), let project = machine.project(ref.project)
                {
                    // MOB-210: the board fills the detail, and a chat opened
                    // from it, or from the list beside, comes over it.
                    NavigationStack {
                        BoardTab(project: project, machine: machine)
                            .navigationTitle(project.name)
                            .navigationBarTitleDisplayMode(.inline)
                            .toolbar { HomeButtons(settings: $settings, starting: $starting) }
                            .navigationDestination(item: $chat) { chat in
                                if let machine = machines.machine(chat.machine) {
                                    ChatView(ref: chat, machine: machine)
                                        .id(chat)
                                }
                            }
                    }
                    .id(ref)
                } else {
                    details
                }
            }
            .navigationSplitViewStyle(.balanced)
        }
        .tint(Theme.accent.color)
        .onAppear { fit(width) }
        .onChange(of: width) { fit(width) }
        // Another project, or the home: the chat beside goes, as a message
        // does in Mail when another mailbox is picked.
        .onChange(of: route) {
            if let chat, route != .needs, route != .project(chat.projectRef) {
                self.chat = nil
            }
        }
        .environment(\.openChat, OpenChat { ref in open(ref) })
        .sheet(isPresented: $settings) {
            SettingsView()
        }
        // Settings shows pairing over itself while it's up.
        .background {
            Color.clear.sheet(item: settings ? .constant(nil) : $pairing.sheet) { start in
                PairSheet(start: start)
            }
        }
        // MOB-164: the new card's chat opens once the sheet has gone.
        .background {
            Color.clear.sheet(isPresented: $starting) {
                StartSheet(model: start) { chat in open(chat) }
            }
        }
    }

    private func tab(of project: ProjectRef) -> Binding<ProjectTab> {
        Binding(get: { tabs[project] ?? .sessions }, set: { tabs[project] = $0 })
    }

    /// The detail column, but for a board that fills it: the chat, or the
    /// project picked, or nothing yet.
    private var details: some View {
        Group {
            if let chat, let machine = machines.machine(chat.machine) {
                ChatView(ref: chat, machine: machine)
                    .id(chat)
            } else if case .project(let ref) = route, let machine = machines.machine(ref.machine),
                let project = machine.project(ref.project)
            {
                ProjectSummary(project: project, machine: machine)
            } else {
                NothingPicked()
            }
        }
        .toolbar {
            if width == .regular {
                HomeButtons(settings: $settings, starting: $starting)
            }
        }
    }

    /// Opens a session's chat from a row of What needs you or Working now,
    /// or a session just started (MOB-164): beside the list on an iPad, and
    /// over its project when they stack, so Back goes to the project.
    private func open(_ ref: ChatRef) {
        if width == .regular {
            if route != .needs {
                route = .project(ref.projectRef)
            }
        } else {
            route = .project(ref.projectRef)
            compact = .detail
        }
        chat = ref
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

/// Opens a session's chat (MOB-120), from wherever a row names one.
struct OpenChat {
    let open: (ChatRef) -> Void

    func callAsFunction(_ ref: ChatRef) {
        open(ref)
    }
}

extension EnvironmentValues {
    @Entry var openChat = OpenChat { _ in }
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
