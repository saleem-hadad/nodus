import NodusKit
import SwiftUI

/// What the app shows beside, or after, its first column.
enum Route: Hashable {
    /// What needs you, on its own: the iPad's list (MOB-210).
    case needs
    case project(ProjectRef)
}

/// The app's first column (27 MOB-103…MOB-114). On an iPhone, or an iPad
/// too narrow for columns, it's the home: What needs you, Working now, then
/// the projects by machine. On an iPad it's the sidebar: What needs you as
/// one row, then the machines with their projects (MOB-210).
struct Sidebar: View {
    @Environment(Machines.self) private var machines
    /// The columns stack, as on an iPhone. The window's size class says so:
    /// a split view's sidebar is always compact itself.
    let stacked: Bool
    @Binding var route: Route?
    @Binding var settings: Bool
    @Binding var starting: Bool

    var body: some View {
        let needs = machines.needs
        List(selection: $route) {
            if !machines.all.isEmpty {
                if stacked {
                    NeedsSections(needs: needs, working: machines.working, opening: .link)
                } else {
                    Section {
                        Label {
                            Text("What needs you")
                                .foregroundStyle(Theme.text)
                        } icon: {
                            Sparkle(size: 16)
                        }
                        .badge(needs.count)
                        .tag(Route.needs)
                        .accessibilityIdentifier("sidebar-needs")
                    }
                    .listRowBackground(Theme.elevated.color)
                }
            }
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
            // On an iPad, the list beside says it, where it's seen in
            // portrait too.
            if machines.all.isEmpty, stacked {
                NoMachines()
            }
        }
        .refreshable { await machines.refresh() }
        .navigationTitle(stacked ? HomeTitle.text(needs.count) : "Nodus")
        .toolbar {
            if stacked {
                HomeButtons(settings: $settings, starting: $starting)
            }
        }
    }
}

/// The home's buttons, top right (MOB-019, MOB-114): Settings, and + to
/// start something in one line (MOB-160). On an iPad they're over the
/// detail, where the corner is in either orientation.
struct HomeButtons: ToolbarContent {
    @Binding var settings: Bool
    @Binding var starting: Bool
    @Environment(Machines.self) private var machines

    var body: some ToolbarContent {
        ToolbarItemGroup(placement: .topBarTrailing) {
            Button("Settings", systemImage: "gearshape") { settings = true }
                .accessibilityIdentifier("settings")
            Button("Start Something", systemImage: "plus") { starting = true }
                .disabled(machines.all.isEmpty)
                .accessibilityIdentifier("start")
        }
    }
}

/// What needs you, then what's working now (MOB-103, MOB-109): the
/// iPhone's home, and the iPad's list beside its sidebar. A row about a
/// session opens its chat (MOB-120); one about a ticket or a view with no
/// session yet opens its project.
struct NeedsSections: View {
    let needs: [NeedRow]
    let working: [WorkingRow]
    let opening: Opening
    @Environment(\.openChat) private var openChat
    @State private var settler = TicketSettler()

    /// How a row opens its project: as a link, in the home's own column,
    /// or by picking it in the sidebar beside.
    enum Opening {
        case link
        case pick(Binding<Route?>)
    }

    var body: some View {
        Section {
            if needs.isEmpty {
                NothingNeedsYou()
            }
            ForEach(needs) { row in
                open(row.ref, chat: row.chat) { NeedRowView(row: row) }
                    .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                        // MOB-107: a ticket's row settles it, unless its
                        // machine is away (MOB-112).
                        if let ticket = row.ticket, !row.machine.readOnly {
                            Button { settler.start(ticket, .markDone) } label: {
                                Label("Mark done", systemImage: "checkmark")
                            }
                            .tint(Theme.done.color)
                            Button { settler.start(ticket, .retry) } label: {
                                Label("Retry", systemImage: "arrow.clockwise")
                            }
                            .tint(Theme.working.color)
                        }
                    }
            }
        }
        .listRowBackground(Theme.elevated.color)
        .ticketSettling(settler)
        if !working.isEmpty {
            Section {
                ForEach(working) { row in
                    open(row.ref, chat: row.chat) { WorkingRowView(row: row) }
                }
            } header: {
                Text("Working now")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Theme.text2)
                    .textCase(nil)
            }
            .listRowBackground(Theme.elevated.color)
        }
    }

    @ViewBuilder
    private func open(_ project: ProjectRef, chat: ChatRef?, @ViewBuilder label: () -> some View) -> some View {
        switch (opening, chat) {
        case (_, let chat?):
            Button { openChat(chat) } label: { label() }
                .foregroundStyle(Theme.text)
        case (.link, nil):
            NavigationLink(value: Route.project(project), label: label)
        case (.pick(let route), nil):
            Button { route.wrappedValue = .project(project) } label: { label() }
        }
    }
}

/// The iPad's What needs you (MOB-210), beside the sidebar: a row opens its
/// project there.
struct NeedsList: View {
    @Environment(Machines.self) private var machines
    @Binding var route: Route?

    var body: some View {
        let needs = machines.needs
        List {
            if !machines.all.isEmpty {
                NeedsSections(needs: needs, working: machines.working, opening: .pick($route))
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Theme.window)
        .overlay {
            if machines.all.isEmpty {
                NoMachines()
            }
        }
        .refreshable { await machines.refresh() }
        .navigationTitle(HomeTitle.text(needs.count))
        .navigationBarTitleDisplayMode(.inline)
    }
}
