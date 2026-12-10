import NodusKit
import SwiftUI

/// A session's chat (27 MOB-120…MOB-124, MOB-132): its rows as the Mac
/// draws them, following the newest while it's at the bottom, with `Load
/// earlier` at the top and a round button back to the newest when you've
/// scrolled up. Under the last row, what Claude is doing while it works,
/// and under the chat the composer (MOB-125). While Claude shows a dialog
/// in its terminal, the `Claude needs you` sheet comes up over it
/// (MOB-144). On a machine that's away, it's the chat as it was last read,
/// under the read-only bar, with no composer (MOB-132).
struct ChatView: View {
    let machine: MachineModel
    @Environment(Machines.self) private var machines
    @State private var mic = MicModel()
    @State private var model: ChatModel
    @State private var reply: ReplyModel
    /// Claude's dialog in the session's terminal (MOB-144).
    @State private var dialog: DialogModel
    /// The composer's field has the keyboard.
    @FocusState private var composing: Bool
    @State private var position = ScrollPosition(edge: .bottom)
    /// The list is at its foot, so it follows the newest row.
    @State private var following = true
    /// The page open full screen (MOB-142).
    @State private var page: OpenPage?

    init(ref: ChatRef, machine: MachineModel) {
        self.machine = machine
        _model = State(initialValue: ChatModel(ref: ref, machine: machine))
        _reply = State(initialValue: ReplyModel(ref: ref, machine: machine))
        _dialog = State(initialValue: DialogModel(ref: ref, machine: machine))
    }

    private var ref: ChatRef { model.ref }

    private var card: SessionCard? {
        machine.card(ref.session, in: ref.project)
    }

    var body: some View {
        ScrollView {
            // The list spans the chat, and each row keeps to the column:
            // following the newest row lines the list's leading edge up
            // with the chat's, so a list inset by the column's margin was
            // left scrolled sideways by it.
            LazyVStack(alignment: .leading, spacing: 0) {
                top
                    .modifier(Column())
                ForEach(Array(model.rows.enumerated()), id: \.element.id) { n, row in
                    ChatRowView(row: row, carryOn: carryOn(row), reply: sending, openPage: opener)
                        .modifier(Arrival(fresh: model.fresh.contains(row.id)) { model.arrived(row.id) })
                        .padding(.top, n == 0 ? 0 : row.isUser || row.header ? 20 : 10)
                        .modifier(Column())
                }
                if let working {
                    working
                        .padding(.top, 12)
                        .modifier(Column())
                        .transition(.opacity)
                }
            }
            .scrollTargetLayout()
            .padding(.top, 12)
            .padding(.bottom, 20)
        }
        .accessibilityIdentifier("chat")
        // A drag down the chat, or a tap on it, puts the keyboard away.
        .scrollDismissesKeyboard(.interactively)
        .simultaneousGesture(TapGesture().onEnded { composing = false })
        .scrollPosition($position)
        .defaultScrollAnchor(.bottom)
        .onScrollGeometryChange(for: Foot.self) { geometry in
            Foot(
                height: geometry.containerSize.height - geometry.contentInsets.top - geometry.contentInsets.bottom,
                atFoot: geometry.visibleRect.maxY >= geometry.contentSize.height - 40)
        } action: { old, new in
            // The keyboard, the composer or the queue above it changed how
            // much of the list shows: one that followed the newest row still
            // does, rather than be left past its foot or short of it.
            if new.height != old.height {
                if following {
                    position.scrollTo(edge: .bottom)
                }
            } else {
                following = new.atFoot
            }
        }
        .onChange(of: model.version) {
            reply.took(model.rows)
            if following {
                position.scrollTo(edge: .bottom)
            }
        }
        // The queue grew or the composer did: the newest row stays in view.
        .onChange(of: reply.queue.count + reply.handed.count) {
            if following {
                position.scrollTo(edge: .bottom)
            }
        }
        .onChange(of: reply.live) {
            if !reply.live {
                reply.stopped()
            }
        }
        .overlay(alignment: .bottom) {
            if !following, !model.rows.isEmpty {
                ToNewest {
                    withAnimation(.easeOut(duration: 0.25)) {
                        position.scrollTo(edge: .bottom)
                    }
                    following = true
                }
                .padding(.bottom, 16)
                .transition(.opacity.combined(with: .offset(y: 8)))
            }
        }
        .animation(.easeOut(duration: 0.18), value: following)
        .background(Theme.window)
        .safeAreaInset(edge: .top, spacing: 0) {
            if machine.readOnly {
                ReadOnlyBar(lastSeen: machine.lastSeen)
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if !machine.readOnly {
                Composer(reply: reply, mic: mic, focused: $composing) {
                    let mac = machines.voice(for: machine)
                    // Only the Mac's own projects hint the words (VOICE-012).
                    let project = mac === machine ? ref.project : nil
                    Task { await mic.tap(mac: mac, projectId: project, put: reply.put) }
                }
            }
        }
        .fullScreenCover(item: $page) { page in
            PageScreen(machine: machine, page: page)
        }
        .sheet(isPresented: $dialog.showing) {
            DialogSheet(model: dialog)
                .presentationDragIndicator(.visible)
        }
        // CHAT-033: words typed in now would answer Claude's question.
        .onChange(of: dialog.dialog != nil, initial: true) { _, asking in
            reply.asking = asking
        }
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) {
                VStack(spacing: 0) {
                    Text(title)
                        .font(.headline)
                        .foregroundStyle(Theme.text)
                        .lineLimit(1)
                    Text(machine.project(ref.project)?.name ?? machine.name)
                        .font(.caption)
                        .foregroundStyle(Theme.text2)
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("chat-title")
            }
            // MOB-149: the sheet closed by hand waits here.
            if dialog.dialog != nil, !dialog.showing {
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        dialog.showing = true
                    } label: {
                        HStack(spacing: 6) {
                            Circle().fill(Theme.waiting).frame(width: 7, height: 7)
                            Text("Claude needs you")
                        }
                        .font(.footnote.weight(.medium))
                    }
                    .accessibilityIdentifier("chat-needs-you")
                }
            }
        }
        .task(id: machine.readOnly) {
            if !machine.readOnly, machine.boards[ref.project] == nil {
                await machine.readBoard(ref.project)
            }
        }
        .onAppear { reply.took(model.rows) }
        .task { await model.follow() }
        .task(id: machine.readOnly) {
            if !machine.readOnly {
                await reply.follow()
            }
        }
        // MOB-145: the session's screen, while it runs and its machine is
        // there; closed when the chat closes (MOB-077).
        .task(id: !machine.readOnly && card?.live == true) {
            if !machine.readOnly, card?.live == true {
                await dialog.follow()
            }
        }
        .onDisappear {
            model.keep()
            mic.cancel()
        }
    }

    private var title: String {
        card?.cardTitle ?? "Session"
    }

    /// What forms send with: none while the machine is away (MOB-132).
    private var sending: ReplyModel? {
        machine.readOnly ? nil : reply
    }

    /// What opens a page card's page: nothing while the machine is away.
    private var opener: ((ChatEntry.Page) -> Void)? {
        guard !machine.readOnly else { return nil }
        return { open($0) }
    }

    /// A page card's page, full screen (MOB-142).
    private func open(_ entry: ChatEntry.Page) {
        guard let view = entry.viewId else { return }
        page = OpenPage(viewId: view, title: entry.title, project: ref.project)
    }

    /// `Continue` for an error row that offers it (MOB-131).
    private func carryOn(_ row: ChatRow) -> (() -> Void)? {
        guard case .apiError(let error) = row.body,
            reply.offersContinue(error, last: row.id == model.lastEntry)
        else { return nil }
        return { reply.carryOn(error) }
    }

    /// Above the rows: `Load earlier`, or why there are none yet.
    @ViewBuilder private var top: some View {
        if model.hasEarlier {
            Button("Load earlier") {
                let first = model.rows.first?.id
                model.loadEarlier()
                if let first {
                    position.scrollTo(id: first, anchor: .top)
                }
            }
            .font(.footnote.weight(.medium))
            .buttonStyle(.bordered)
            .buttonBorderShape(.capsule)
            .tint(Theme.text2.color)
            .frame(maxWidth: .infinity)
            .padding(.bottom, 16)
            .accessibilityIdentifier("chat-load-earlier")
        }
        if model.unsupported {
            Quiet("\(machine.name) needs an update to show this chat.")
        } else if !model.loaded {
            if machine.readOnly {
                Quiet("This chat wasn’t read before \(machine.name) went away.")
            } else if let problem = model.problem {
                Quiet(problem)
            } else {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Loading…").foregroundStyle(Theme.text2)
                }
                .frame(maxWidth: .infinity)
                .padding(.top, 40)
            }
        } else if model.rows.isEmpty {
            VStack(spacing: 12) {
                ClaudeAvatar(size: 40)
                Text("Nothing here yet")
                    .foregroundStyle(Theme.text2)
            }
            .frame(maxWidth: .infinity)
            .padding(.top, 60)
        }
    }

    /// What Claude is doing, while it works or waits on the user (MOB-124),
    /// and only while the phone can see it.
    private var working: WorkingLine? {
        guard !machine.readOnly, model.loaded, let card, card.live else { return nil }
        switch card.status {
        case .working:
            return WorkingLine(
                waiting: false, doing: ChatWords.doing(model.rows), since: machine.turnStarted[ref.session])
        case .waiting:
            return WorkingLine(waiting: true, doing: "", since: nil)
        default:
            return nil
        }
    }
}

/// A row in the chat's column: 16 points in from the chat's sides, and at
/// most 760 wide on an iPad's wide detail, as on the Mac, in the middle.
private struct Column: ViewModifier {
    func body(content: Content) -> some View {
        content
            .frame(maxWidth: 760, alignment: .leading)
            .padding(.horizontal, 16)
            .frame(maxWidth: .infinity)
    }
}

/// How much of the chat's list shows, and whether its foot does.
private struct Foot: Equatable {
    var height: CGFloat
    var atFoot: Bool
}

/// The round button back to the newest row (MOB-122, CHAT-036).
private struct ToNewest: View {
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: "chevron.down")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(Theme.text)
                .frame(width: 38, height: 38)
                .background(Theme.elevated, in: Circle())
                .overlay(Circle().strokeBorder(Theme.border, lineWidth: 0.5))
                .shadow(color: .black.opacity(0.12), radius: 6, y: 2)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Newest")
        .accessibilityIdentifier("chat-to-newest")
    }
}

/// A line of quiet words in the chat's place.
private struct Quiet: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(text)
            .foregroundStyle(Theme.text2)
            .multilineTextAlignment(.center)
            .frame(maxWidth: .infinity)
            .padding(.top, 40)
            .padding(.horizontal, 24)
    }
}

/// How a row comes in (MOB-123): one that came while the chat was up fades
/// and rises 6 points into place over 200 ms; nothing springs. The rows the
/// chat opened with, and every row with Reduce Motion, are already there.
private struct Arrival: ViewModifier {
    let fresh: Bool
    let arrived: () -> Void
    @State private var shown = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        let still = !fresh || reduceMotion || shown
        content
            .opacity(still ? 1 : 0)
            .offset(y: still ? 0 : 6)
            .onAppear {
                guard fresh else { return }
                if reduceMotion {
                    arrived()
                    return
                }
                withAnimation(.easeOut(duration: 0.2)) {
                    shown = true
                } completion: {
                    arrived()
                }
            }
    }
}
