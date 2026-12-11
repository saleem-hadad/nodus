import NodusKit
import Observation
import SwiftUI

/// The Rails tab (27 MOB-180…MOB-185): each of the project's rails, oldest
/// first, headed by its name and counts, then its tickets in needs order,
/// each saying what it's doing, and what its footer says when it's paused
/// or waits for the server's host. Tapping a ticket opens its session's
/// chat (MOB-182); one that needs you has Retry and Mark done (MOB-183).
/// Board events keep it up (MOB-184); pulling down asks again (MOB-117).
struct RailsList: View {
    let project: Project
    let machine: MachineModel
    @Environment(\.openChat) private var openChat
    @State private var settler = TicketSettler()
    /// A ticket with no session yet, tapped (MOB-182).
    @State private var notStarted: TicketGlance?

    var body: some View {
        let rails = machine.rails(of: project.id)
        List {
            if let rails, !machine.noRails {
                ForEach(rails) { rail in
                    RailSection(
                        rail: rail, readOnly: machine.readOnly, settler: settler,
                        open: open, settle: settle)
                }
            }
        }
        .listStyle(.insetGrouped)
        .accessibilityIdentifier("rails")
        .scrollContentBackground(.hidden)
        .overlay {
            if machine.noRails {
                RailsSay(text: "This server has no rails yet.", id: "rails-none-on-server")
            } else if let rails {
                if rails.isEmpty {
                    RailsSay(text: "No rails on this board.", id: "rails-none")
                }
            } else if machine.readOnly {
                RailsSay(text: "Its rails weren’t read before \(machine.name) went away.", id: "rails-unread")
            } else if machine.boards[project.id] != nil {
                RailsSay(text: "Its rails can’t be read.", id: "rails-unreadable")
            } else {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Loading…").foregroundStyle(Theme.text2)
                }
            }
        }
        .task(id: "\(project.id) \(machine.readOnly)") {
            if !machine.readOnly {
                await machine.readBoard(project.id)
            }
        }
        .refreshable {
            await machine.refresh()
            await machine.readBoard(project.id)
        }
        .ticketSettling(settler)
        .alert(
            "It hasn’t started yet.", isPresented: Binding { notStarted != nil } set: { if !$0 { notStarted = nil } },
            presenting: notStarted
        ) { _ in
            Button("OK", role: .cancel) {}
        } message: { ticket in
            Text(ticket.state)
        }
    }

    private func open(_ ticket: TicketGlance) {
        guard let session = ticket.sessionId else {
            notStarted = ticket
            return
        }
        openChat(ChatRef(machine: machine.id, project: project.id, session: session))
    }

    private func settle(_ ticket: TicketGlance, _ settling: Settling) {
        settler.start(.init(id: ticket.id, label: ticket.label, machine: machine, project: project.id), settling)
    }
}

/// A rail: its name and counts over its tickets, and its footer under them.
private struct RailSection: View {
    let rail: RailGlance
    let readOnly: Bool
    let settler: TicketSettler
    let open: (TicketGlance) -> Void
    let settle: (TicketGlance, Settling) -> Void

    var body: some View {
        Section {
            ForEach(rail.tickets) { ticket in
                TicketRow(
                    ticket: ticket, rail: rail.id, settling: !readOnly && ticket.needsYou == true,
                    busy: settler.busy.contains(ticket.id), open: open, settle: settle)
            }
        } header: {
            VStack(alignment: .leading, spacing: 2) {
                Text(rail.name)
                    .font(.headline)
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                RailCounts(counts: rail.counts)
            }
            .textCase(nil)
            .padding(.top, 4)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("rail-\(rail.id)")
        } footer: {
            if let footer = rail.footer {
                Text(footer.text)
                    .font(.footnote)
                    .foregroundStyle(footer.waiting == true ? Theme.waiting : Theme.text3)
                    .accessibilityIdentifier("rail-footer-\(rail.id)")
            }
        }
        .listRowBackground(Theme.elevated.color)
    }
}

/// `2 waiting · 1 working · 1 needs you · 4 done` (MOB-180), the `needs
/// you` part in the waiting colour, as the Mac's footer draws it.
private struct RailCounts: View {
    let counts: [RailCount]

    var body: some View {
        counts.enumerated().reduce(Text("")) { line, part in
            let (at, count) = part
            let words = Text(count.text).foregroundStyle(count.needsYou == true ? Theme.waiting : Theme.text2)
            return at == 0 ? words : line + Text(" · ").foregroundStyle(Theme.text3) + words
        }
        .font(.subheadline.monospacedDigit())
        .lineLimit(2)
    }
}

/// A ticket: its status mark, `T-41` and its title, and what it's doing,
/// in the words of its card on the Mac (TICKET-020). One that needs you
/// has Retry and Mark done under them, unless its machine is away. The
/// place of one that moved on is drawn quietly.
private struct TicketRow: View {
    let ticket: TicketGlance
    let rail: String
    let settling: Bool
    let busy: Bool
    let open: (TicketGlance) -> Void
    let settle: (TicketGlance, Settling) -> Void

    private var movedOn: Bool { ticket.status == .movedOn }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Button { open(ticket) } label: {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    TicketMark(status: ticket.status)
                        .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
                    VStack(alignment: .leading, spacing: 2) {
                        (Text(ticket.label).font(.subheadline.monospacedDigit().weight(.medium))
                            .foregroundStyle(Theme.text2)
                            + Text("  ") + Text(ticket.title).foregroundStyle(movedOn ? Theme.text2 : Theme.text))
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(ticket.state)
                            .font(.subheadline)
                            .foregroundStyle(ticket.needsYou == true ? Theme.waiting : Theme.text3)
                            .lineLimit(3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
                // RAIL-046: waiting for what it needs.
                .opacity(ticket.unmet == true ? 0.6 : 1)
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("ticket-\(rail)-\(ticket.id)")
            if settling {
                // Each on one line, in an iPad's narrow column too.
                HStack(spacing: 8) {
                    Button { settle(ticket, .retry) } label: {
                        Label("Retry", systemImage: "arrow.clockwise").lineLimit(1)
                    }
                    .fixedSize()
                    .accessibilityIdentifier("retry-\(ticket.id)")
                    Button { settle(ticket, .markDone) } label: {
                        Label("Mark done", systemImage: "checkmark").lineLimit(1)
                    }
                    .fixedSize()
                    .accessibilityIdentifier("mark-done-\(ticket.id)")
                    if busy {
                        ProgressView().controlSize(.small)
                    }
                }
                .buttonStyle(.bordered)
                .labelStyle(.titleAndIcon)
                .controlSize(.small)
                .disabled(busy)
                .padding(.leading, 22)
            }
        }
        .padding(.vertical, 2)
        // The separator under the words, past the mark, as when there are
        // no buttons, whose label the list would line it up with.
        .alignmentGuide(.listRowSeparatorLeading) { _ in 22 }
    }
}

/// A ticket's status mark (23 RAIL-045): a dot, quiet while it waits, in
/// the working colour while it works or is checked, in the waiting colour
/// while it needs you; a check once done; an arrow where one moved on.
private struct TicketMark: View {
    let status: TicketStatus

    var body: some View {
        Group {
            switch status {
            case .done:
                Image(systemName: "checkmark")
                    .font(.system(size: 10, weight: .bold))
                    .foregroundStyle(Theme.done)
            case .movedOn:
                Image(systemName: "arrow.turn.down.right")
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(Theme.text3)
            default:
                Circle()
                    .fill(color)
                    .frame(width: 8, height: 8)
            }
        }
        .frame(width: 10, height: 10)
        .accessibilityHidden(true)
    }

    private var color: ThemeColor {
        switch status {
        case .working, .checking: Theme.working
        case .needsYou: Theme.waiting
        default: Theme.text3
        }
    }
}

/// What the tab says with no rails to show, still.
private struct RailsSay: View {
    let text: String
    let id: String

    var body: some View {
        Text(text)
            .font(.subheadline)
            .foregroundStyle(Theme.text2)
            .multilineTextAlignment(.center)
            .padding(32)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityIdentifier(id)
    }
}

enum RailsTab {
    /// A server from before rails doesn't say it has them in its hello
    /// (SRV-222), and the tab says so (MOB-185). A Mac always has them, and
    /// a machine not heard from yet is taken to.
    static func noRails(_ hello: Hello?) -> Bool {
        guard let hello, hello.kind == .server else { return false }
        return !hello.features.contains("rails")
    }
}

/// How a ticket that needs you is settled (MOB-183).
enum Settling {
    case retry
    case markDone
}

/// Retry and Mark done for tickets that need you (MOB-107, MOB-183), from
/// the Rails tab or a row of What needs you: Retry goes at once, Mark done
/// asks first, `Mark T-<n> done? Its rail moves on.`; a ticket shows busy
/// while its machine answers, and one that turns it down says why in its
/// own words.
@MainActor @Observable
final class TicketSettler {
    struct Ticket: Identifiable {
        let id: String
        /// `T-41`.
        let label: String
        let machine: MachineModel
        let project: Project.ID
    }

    /// The ticket whose Mark done waits for a yes.
    var asking: Ticket?
    private(set) var busy: Set<String> = []
    /// Why the last one failed, in its machine's words.
    var problem: String?

    func start(_ ticket: Ticket, _ settling: Settling) {
        switch settling {
        case .retry: run(ticket, .retry)
        case .markDone: asking = ticket
        }
    }

    /// Mark done, once asked.
    func markDone() {
        guard let ticket = asking else { return }
        asking = nil
        run(ticket, .markDone)
    }

    private func run(_ ticket: Ticket, _ settling: Settling) {
        guard !busy.contains(ticket.id) else { return }
        busy.insert(ticket.id)
        Task {
            defer { busy.remove(ticket.id) }
            do {
                try await ticket.machine.settle(ticket.id, in: ticket.project, by: settling)
            } catch {
                problem = MachineModel.why(error)
            }
        }
    }
}

extension View {
    /// Mark done's question and a failed settle's words, for `settler`'s
    /// tickets.
    func ticketSettling(_ settler: TicketSettler) -> some View {
        modifier(TicketSettling(settler: settler))
    }
}

private struct TicketSettling: ViewModifier {
    @Bindable var settler: TicketSettler

    func body(content: Content) -> some View {
        content
            .alert(
                "Mark \(settler.asking?.label ?? "it") done?",
                isPresented: Binding { settler.asking != nil } set: { if !$0 { settler.asking = nil } }
            ) {
                Button("Mark done") { settler.markDone() }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Its rail moves on.")
            }
            .alert(
                settler.problem ?? "", isPresented: Binding { settler.problem != nil } set: { if !$0 { settler.problem = nil } }
            ) {
                Button("OK", role: .cancel) {}
            }
    }
}
