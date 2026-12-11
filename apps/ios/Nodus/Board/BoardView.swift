import NodusKit
import SwiftUI
import UIKit

/// A project's Board tab (27 MOB-200…MOB-209): its board drawn natively
/// from `board:load`, read in Rust by the Mac's rules, kept live by the
/// machine's events (MOB-208), and opened fitted to what's on it
/// (MOB-201). An away machine's opens as it was last read (MOB-112).
struct BoardTab: View {
    let project: Project
    let machine: MachineModel

    var body: some View {
        Group {
            if let scene = machine.scene(of: project.id) {
                BoardSurface(scene: scene, project: project, machine: machine)
            } else if machine.readOnly {
                NotYet(
                    systemImage: "square.on.square", title: "Board",
                    text: "Its board wasn’t read before \(machine.name) went away.", id: "board-unread")
            } else {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Loading…").foregroundStyle(Theme.text2)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(Theme.canvas)
        .task(id: "\(project.id) \(machine.readOnly)") {
            if !machine.readOnly {
                await machine.readBoard(project.id)
            }
        }
    }
}

/// The board itself: a `Canvas` with the scene drawn in it, panned with a
/// drag, zoomed with a pinch about the fingers, within the Mac's zoom
/// range (MOB-200), with Fit at its foot. What can be tapped is also an
/// accessibility element where it's drawn. Tapping a card opens its chat,
/// a view its page full screen, a ticket its session (MOB-207); on an iPad
/// the first tap selects.
///
/// On an iPad the board changes too (MOB-220…MOB-235): UIKit's gestures
/// take the fingers and Pencil (`BoardTouches`), the toolbar adds notes,
/// shapes and ink, and each change shows at once and goes to the board's
/// machine as its own calls (`MachineModel.change`). A read-only board only
/// pans, zooms and opens things (MOB-235).
struct BoardSurface: View {
    let scene: BoardScene
    let project: Project
    let machine: MachineModel
    @Environment(\.openChat) private var openChat
    /// Nil until the board has been fitted to the view.
    @State private var viewport: BoardViewport?
    /// The viewport as a pan or a pinch began, and as the pinch last left it.
    @State private var gestureStart: BoardViewport?
    @State private var pinched: BoardViewport?
    @State private var editor = BoardEditor()
    @State private var page: OpenPage?
    /// A ticket with no session yet, tapped (MOB-182).
    @State private var unstarted: BoardChip?
    /// A running card whose Archive waits to be sure (MOB-224).
    @State private var archiving: BoardThing?
    @State private var pictures: [String: UIImage] = [:]
    /// When the phone last said where it is (MOB-206).
    @State private var said = Date.distantPast
    /// The keyboard is up for a note's or shape's words (MOB-227).
    @FocusState private var typingFocused: Bool

    private static let iPad = UIDevice.current.userInterfaceIdiom == .pad

    /// What's drawn: the board as a finger moves something, else as it is.
    private var drawn: BoardScene {
        editor.preview ?? scene
    }

    /// It changes here: an iPad's, from a machine that's there (MOB-235).
    private var editable: Bool {
        Self.iPad && machine.canChange(project.id)
    }

    var body: some View {
        GeometryReader { geometry in
            let size = geometry.size
            let shown = viewport ?? scene.fitted(in: size) ?? BoardViewport(x: 0, y: 0, zoom: 1)
            ZStack(alignment: .topLeading) {
                Canvas { context, size in
                    dots(&context, size: size, viewport: shown)
                    var board = context
                    board.translateBy(x: shown.x, y: shown.y)
                    board.scaleBy(x: shown.zoom, y: shown.zoom)
                    BoardPainter(scene: drawn, pictures: pictures, selected: editor.selected).paint(&board)
                    cursors(&context, viewport: shown)
                }
                .accessibilityElement()
                .accessibilityLabel("Board")
                .accessibilityIdentifier("board")
                if Self.iPad {
                    BoardTouches(
                        events: events(shown, size: size), pen: editable && editor.tool == .pen,
                        erasing: editable && editor.erasing, draws: editable,
                        ink: UIColor(Theme.ink(editor.inkColor).color))
                }
                things(shown)
                if Self.iPad {
                    marks(shown)
                }
                if scene.items.isEmpty {
                    Text("Nothing on this board yet")
                        .foregroundStyle(Theme.text2)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .allowsHitTesting(false)
                }
                if let menu = editor.menu {
                    menuCard(menu.thing)
                        .position(menuSpot(menu.at, in: size))
                }
            }
            .contentShape(Rectangle())
            .gesture(panAndPinch(shown), including: Self.iPad ? .subviews : .all)
            .simultaneousGesture(
                SpatialTapGesture().onEnded { tap(at: $0.location, viewport: shown) },
                including: Self.iPad ? .subviews : .all)
            .overlay(alignment: .bottomTrailing) {
                Button {
                    viewport = scene.fitted(in: size)
                } label: {
                    Label("Fit", systemImage: "arrow.up.left.and.down.right.magnifyingglass")
                        .font(.subheadline.weight(.medium))
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .background(.regularMaterial, in: Capsule())
                }
                .tint(Theme.text.color)
                .padding(16)
                .accessibilityIdentifier("board-fit")
            }
            .overlay(alignment: .leading) {
                if editable {
                    BoardToolbar(editor: editor, canUndo: !(machine.undos[project.id] ?? []).isEmpty) {
                        undo()
                    }
                    .padding(.leading, 12)
                }
            }
            .overlay(alignment: .top) {
                VStack(spacing: 8) {
                    if editor.linkingFrom != nil {
                        banner("Tap what to link to", id: "board-linking") {
                            Button("Cancel") { editor.linkingFrom = nil }
                                .accessibilityIdentifier("board-linking-cancel")
                        }
                    }
                    if let problem = editor.problem {
                        banner(problem, id: "board-problem") { EmptyView() }
                    }
                    if editor.typing != nil {
                        words
                    }
                }
                .padding(.top, 12)
            }
            .overlay(alignment: .topTrailing) {
                Peers(peers: machine.peers[project.id] ?? [])
                    .padding(12)
            }
            .clipped()
            .onChange(of: shown) { _, now in tell(now) }
            .task(id: project.id) {
                // SRV-180's pace: said again every 4 s, so a quiet reader
                // doesn't drop out.
                while !Task.isCancelled {
                    machine.show(board: project.id, viewport: viewport ?? scene.fitted(in: size))
                    try? await Task.sleep(for: .seconds(4))
                }
            }
        }
        .onDisappear { machine.show(board: nil, viewport: nil) }
        .onChange(of: editable) { _, can in
            if !can {
                editor.tool = .pointer
                editor.erasing = false
                editor.menu = nil
                editor.typing = nil
                editor.linkingFrom = nil
            }
        }
        .task(id: scene.items.count) { await fetchPictures() }
        .fullScreenCover(item: $page) { page in
            PageScreen(machine: machine, page: page)
        }
        .alert(
            "It hasn’t started yet.", isPresented: .init(get: { unstarted != nil }, set: { if !$0 { unstarted = nil } }),
            presenting: unstarted
        ) { _ in
            Button("OK") {}
        } message: { chip in
            Text(chip.state)
        }
        .alert(
            "Archive this card?", isPresented: .init(get: { archiving != nil }, set: { if !$0 { archiving = nil } }),
            presenting: archiving
        ) { thing in
            Button("Archive", role: .destructive) { change(.remove(id: thing.id)) }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Claude is running in it, and stops.")
        }
    }

    // MARK: Moving the board

    /// A drag pans; a pinch zooms about where the fingers came down,
    /// within the Mac's range; both at once do both (MOB-200). An iPad's
    /// come through `BoardTouches` instead.
    private func panAndPinch(_ shown: BoardViewport) -> some Gesture {
        SimultaneousGesture(DragGesture(), MagnifyGesture())
            .onChanged { value in
                let start = gestureStart ?? shown
                if gestureStart == nil {
                    gestureStart = start
                }
                var moved = pinched ?? start
                if let pinch = value.second {
                    let zoom = min(max(start.zoom * pinch.magnification, scene.minZoom), scene.maxZoom)
                    let anchor = pinch.startLocation
                    // The board point under the fingers stays there.
                    moved = BoardViewport(
                        x: anchor.x - (anchor.x - start.x) / start.zoom * zoom,
                        y: anchor.y - (anchor.y - start.y) / start.zoom * zoom, zoom: zoom)
                    pinched = moved
                }
                if let drag = value.first {
                    moved.x += drag.translation.width
                    moved.y += drag.translation.height
                }
                viewport = moved
            }
            .onEnded { _ in
                gestureStart = nil
                pinched = nil
            }
    }

    /// MOB-206: where the phone is looking, at most every 50 ms.
    private func tell(_ shown: BoardViewport) {
        guard Date.now.timeIntervalSince(said) > 0.05 else { return }
        said = .now
        machine.show(board: project.id, viewport: shown)
    }

    /// A point on the view as a board point.
    private func board(_ point: CGPoint, _ viewport: BoardViewport) -> CGPoint {
        CGPoint(x: (point.x - viewport.x) / viewport.zoom, y: (point.y - viewport.y) / viewport.zoom)
    }

    /// A board box on the view.
    private func screen(_ rect: CGRect, _ viewport: BoardViewport) -> CGRect {
        CGRect(
            x: rect.minX * viewport.zoom + viewport.x, y: rect.minY * viewport.zoom + viewport.y,
            width: rect.width * viewport.zoom, height: rect.height * viewport.zoom)
    }

    // MARK: Taps

    /// MOB-207: an iPhone's tap opens what it lands on, the topmost first.
    /// A note or shape over a card takes the tap, and does nothing with it.
    private func tap(at location: CGPoint, viewport: BoardViewport) {
        guard let hit = scene.thing(at: board(location, viewport)) else { return }
        open(hit)
    }

    private func open(_ thing: BoardThing) {
        switch thing.opens {
        case .chat(let session):
            openChat(ChatRef(machine: machine.id, project: project.id, session: session))
        case .page(let view):
            page = OpenPage(viewId: view.id, title: view.title, project: project.id)
        case .ticket(let chip):
            if let session = chip.sessionId {
                openChat(ChatRef(machine: machine.id, project: project.id, session: session))
            } else {
                unstarted = chip
            }
        case nil:
            break
        }
    }

    // MARK: Fingers on an iPad (MOB-220…MOB-229)

    private func events(_ shown: BoardViewport, size: CGSize) -> BoardTouches.Events {
        BoardTouches.Events(
            viewport: { viewport ?? scene.fitted(in: size) ?? BoardViewport(x: 0, y: 0, zoom: 1) },
            setViewport: { viewport = $0 },
            zoomRange: scene.minZoom...scene.maxZoom,
            tap: { fingerTap(at: $0, shown) },
            doubleTap: { fingerDoubleTap(at: $0, shown) },
            longPress: { fingerLongPress(at: $0, shown) },
            drag: { fingerDrag($0, from: $1, to: $2, shown) },
            erase: { erase($0, done: $1, shown) },
            stroke: { points, at in change(.ink(points: points, color: editor.inkColor, zoom: at.zoom)) },
            toggleEraser: {
                if editable {
                    editor.erasing.toggle()
                }
            })
    }

    /// MOB-221, MOB-225, MOB-226: a tap selects, and a tap on what's
    /// selected opens it; on empty board it clears. With `Note` or a shape
    /// picked it puts one there, open for words (MOB-227); after `Link
    /// from here` it ends the link.
    private func fingerTap(at location: CGPoint, _ shown: BoardViewport) {
        editor.menu = nil
        let point = board(location, shown)
        let hit = scene.thing(at: point)
        if editable {
            switch editor.tool {
            case .note:
                editor.tool = .pointer
                add(.addNote(x: point.x, y: point.y))
                return
            case .shape(let kind):
                editor.tool = .pointer
                add(.addShape(shape: kind, x: point.x, y: point.y, zoom: shown.zoom))
                return
            default:
                break
            }
            if let from = editor.linkingFrom {
                editor.linkingFrom = nil
                if let hit, hit.links, hit.id != from {
                    change(.link(from: from, to: hit.id))
                }
                return
            }
        }
        guard let hit else {
            editor.selected = nil
            return
        }
        if editor.selected != hit.id {
            editor.selected = hit.id
            return
        }
        open(hit)
    }

    /// A new note or shape, selected and open for its words (MOB-227).
    private func add(_ edit: BoardEdit) {
        change(edit) { made in
            guard let made else { return }
            editor.selected = made
            editor.typing = (made, "")
        }
    }

    /// MOB-227: a double-tap on a note or shape types into it again.
    private func fingerDoubleTap(at location: CGPoint, _ shown: BoardViewport) {
        guard editable, editor.tool == .pointer, let hit = scene.thing(at: board(location, shown)), hit.types else {
            return
        }
        editor.selected = hit.id
        editor.typing = (hit.id, words(of: hit.id))
    }

    private func words(of id: String) -> String {
        for item in scene.items {
            switch item {
            case .note(let note) where note.id == id: return note.text
            case .shape(let shape) where shape.id == id: return shape.text
            default: continue
            }
        }
        return ""
    }

    /// MOB-224: a long-press opens the menu of what's under the finger,
    /// ink and links too.
    private func fingerLongPress(at location: CGPoint, _ shown: BoardViewport) {
        guard editor.tool == .pointer || !editable,
            let hit = scene.anything(at: board(location, shown), reach: 12 / shown.zoom),
            !menuItems(hit).isEmpty
        else {
            editor.menu = nil
            return
        }
        editor.selected = hit.id
        editor.menu = (hit, location)
    }

    private enum MenuItem {
        case open, link, delete
    }

    /// `Open`, `Link from here` and `Delete`, where each does something.
    private func menuItems(_ thing: BoardThing) -> [MenuItem] {
        var items: [MenuItem] = []
        if thing.opens != nil {
            items.append(.open)
        }
        if editable, thing.links {
            items.append(.link)
        }
        if editable, thing.deletes {
            items.append(.delete)
        }
        return items
    }

    private func menuCard(_ thing: BoardThing) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(menuItems(thing).enumerated()), id: \.offset) { _, item in
                let (title, symbol, id): (String, String, String) =
                    switch item {
                    case .open: ("Open", "arrow.up.forward.square", "board-menu-open")
                    case .link: ("Link from here", "arrow.right", "board-menu-link")
                    case .delete:
                        thing.kind.isCard
                            ? ("Archive", "archivebox", "board-menu-delete") : ("Delete", "trash", "board-menu-delete")
                    }
                Button(role: item == .delete ? .destructive : nil) {
                    editor.menu = nil
                    pick(item, on: thing)
                } label: {
                    Label(title, systemImage: symbol)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .contentShape(Rectangle())
                }
                .accessibilityIdentifier(id)
            }
        }
        .frame(width: 210)
        .tint(Theme.text.color)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
        .shadow(color: .black.opacity(0.15), radius: 12, y: 4)
    }

    /// Where the menu sits: beside the finger, on the board.
    private func menuSpot(_ at: CGPoint, in size: CGSize) -> CGPoint {
        CGPoint(
            x: min(max(at.x + 115, 115), max(size.width - 115, 115)),
            y: min(max(at.y + 80, 80), max(size.height - 80, 80)))
    }

    private func pick(_ item: MenuItem, on thing: BoardThing) {
        switch item {
        case .open:
            open(thing)
        case .link:
            editor.linkingFrom = thing.id
        case .delete:
            editor.selected = nil
            if case .card(_, _, true) = thing.kind {
                archiving = thing
            } else {
                change(.remove(id: thing.id))
            }
        }
    }

    /// MOB-222, MOB-223, MOB-225: one finger drags a selected thing's
    /// handle to resize it, its edge dot to draw a link, a thing to move it,
    /// or empty board to pan.
    private func fingerDrag(_ phase: BoardTouches.DragPhase, from: CGPoint, to: CGPoint, _ shown: BoardViewport) {
        if phase == .began {
            editor.menu = nil
            editor.dragging = dragging(from: from, shown)
        }
        guard let dragging = editor.dragging else { return }
        if phase == .cancelled {
            // Two fingers took over: what one was doing is dropped.
            editor.preview = nil
            editor.linkLine = nil
            editor.trail = []
            editor.dragging = nil
            return
        }
        let ended = phase == .ended
        switch dragging {
        case .pan(let start):
            viewport = BoardViewport(x: start.x + to.x - from.x, y: start.y + to.y - from.y, zoom: start.zoom)
        case .erase:
            erase((editor.trail.isEmpty ? [from] : editor.trail) + [to], done: ended, shown)
        case .move(let id):
            let zoom = shown.zoom
            follow(.move(ids: [id], dx: (to.x - from.x) / zoom, dy: (to.y - from.y) / zoom), ended: ended)
        case .resize(let id, let corner):
            let zoom = shown.zoom
            follow(.resize(id: id, corner: corner, dx: (to.x - from.x) / zoom, dy: (to.y - from.y) / zoom), ended: ended)
        case .link(let id):
            if ended {
                editor.linkLine = nil
                if let target = scene.thing(at: board(to, shown)), target.links, target.id != id {
                    change(.link(from: id, to: target.id))
                }
            } else {
                editor.linkLine = (from, to)
            }
        }
        if ended {
            editor.dragging = nil
        }
    }

    /// Shown as it goes, made when the finger lifts.
    private func follow(_ edit: BoardEdit, ended: Bool) {
        if ended {
            change(edit)
        } else {
            editor.preview = machine.preview(edit, on: project.id)
        }
    }

    private func dragging(from: CGPoint, _ shown: BoardViewport) -> BoardEditor.Dragging {
        if editable, editor.erasing, editor.tool == .pen {
            editor.trail = []
            return .erase
        }
        guard editable, editor.tool == .pointer else { return .pan(shown) }
        if let selected = editor.selected, let thing = scene.thing(id: selected), let rect = thing.rect {
            let box = screen(rect, shown)
            if thing.resizes, let corner = Self.corners(of: box).first(where: { Self.reaches(from, $0.at) })?.corner {
                return .resize(selected, corner)
            }
            if thing.links, Self.edgeDots(of: box).contains(where: { Self.reaches(from, $0) }) {
                return .link(selected)
            }
        }
        if let hit = scene.thing(at: board(from, shown)), hit.moves {
            editor.selected = hit.id
            return .move(hit.id)
        }
        return .pan(shown)
    }

    /// MOB-231: the eraser's trail as it goes; the strokes it touched go
    /// when it lifts.
    private func erase(_ path: [CGPoint], done: Bool, _ shown: BoardViewport) {
        guard done else {
            editor.trail = path
            return
        }
        editor.trail = []
        let points = path.flatMap { p -> [Double] in
            let at = board(p, shown)
            return [at.x, at.y]
        }
        change(.erase(points: points, zoom: shown.zoom))
    }

    /// Makes a change (MOB-228): it shows at once; one the machine turns
    /// down says why, and the board is read again.
    private func change(_ edit: BoardEdit, then made: ((String?) -> Void)? = nil) {
        Task {
            editor.preview = nil
            do {
                let id = try await machine.change(edit, on: project.id)
                made?(id)
            } catch {
                editor.say(MachineModel.why(error))
            }
        }
    }

    /// MOB-233: the iPad's own last change, taken back.
    private func undo() {
        editor.menu = nil
        editor.typing = nil
        Task {
            do {
                try await machine.undo(on: project.id)
            } catch {
                editor.say(MachineModel.why(error))
            }
        }
    }

    // MARK: What's drawn over the board on an iPad

    /// How near a finger comes to a handle or a dot to take it.
    private static let reach: CGFloat = 22

    private static func reaches(_ finger: CGPoint, _ spot: CGPoint) -> Bool {
        hypot(finger.x - spot.x, finger.y - spot.y) <= reach
    }

    /// MOB-223: a box's corners, for its handles.
    private static func corners(of box: CGRect) -> [(corner: BoardCorner, at: CGPoint)] {
        [
            (.topLeft, CGPoint(x: box.minX, y: box.minY)), (.topRight, CGPoint(x: box.maxX, y: box.minY)),
            (.bottomLeft, CGPoint(x: box.minX, y: box.maxY)), (.bottomRight, CGPoint(x: box.maxX, y: box.maxY)),
        ]
    }

    /// MOB-225, spec 14: the edge dots, 14 points out from each side's
    /// middle (`DOT_OUT_PX`).
    private static func edgeDots(of box: CGRect) -> [CGPoint] {
        [
            CGPoint(x: box.midX, y: box.minY - 14), CGPoint(x: box.maxX + 14, y: box.midY),
            CGPoint(x: box.midX, y: box.maxY + 14), CGPoint(x: box.minX - 14, y: box.midY),
        ]
    }

    private static let sides = ["top", "right", "bottom", "left"]

    /// The selected thing's handles and edge dots, a link being drawn and
    /// the eraser's trail, at the same size whatever the zoom. Each handle
    /// and dot is an element, for VoiceOver and the tests.
    private func marks(_ shown: BoardViewport) -> some View {
        let selected =
            editable && editor.tool == .pointer && editor.dragging == nil
            ? editor.selected.flatMap { drawn.thing(id: $0) } : nil
        let box = selected?.rect.map { screen($0, shown) }
        return ZStack(alignment: .topLeading) {
            if let selected, let box {
                if selected.links {
                    ForEach(Array(Self.edgeDots(of: box).enumerated()), id: \.offset) { side, at in
                        Circle()
                            .fill(Theme.accent)
                            .frame(width: 10, height: 10)
                            .frame(width: Self.reach, height: Self.reach)
                            .position(at)
                            .accessibilityElement()
                            .accessibilityLabel("Link from here")
                            .accessibilityIdentifier("board-dot-\(Self.sides[side])")
                    }
                }
                if selected.resizes {
                    ForEach(Self.corners(of: box), id: \.corner) { corner, at in
                        RoundedRectangle(cornerRadius: 3)
                            .fill(Theme.elevated)
                            .stroke(Theme.accent, lineWidth: 2)
                            .frame(width: 12, height: 12)
                            .frame(width: Self.reach, height: Self.reach)
                            .position(at)
                            .accessibilityElement()
                            .accessibilityLabel("Resize")
                            .accessibilityIdentifier("board-handle-\(corner.rawValue)")
                    }
                }
            }
            if let line = editor.linkLine {
                Path { path in
                    path.move(to: line.from)
                    path.addLine(to: line.to)
                }
                .stroke(Theme.accent, style: StrokeStyle(lineWidth: 2, lineCap: .round, dash: [6, 4]))
                Circle().fill(Theme.accent).frame(width: 10, height: 10).position(line.to)
            }
            if editor.trail.count > 1 {
                Path { path in
                    path.addLines(editor.trail)
                }
                .stroke(Theme.text3, style: StrokeStyle(lineWidth: 12, lineCap: .round, lineJoin: .round))
                .opacity(0.35)
            }
        }
        .allowsHitTesting(false)
    }

    /// MOB-227: a note's or shape's words, typed with the keyboard.
    private var words: some View {
        let text = Binding(
            get: { editor.typing?.text ?? "" },
            set: { editor.typing?.text = $0 })
        return VStack(alignment: .trailing, spacing: 8) {
            TextField("Words", text: text, axis: .vertical)
                .lineLimit(2...6)
                .textFieldStyle(.plain)
                .padding(10)
                .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 8))
                .focused($typingFocused)
                .onAppear { typingFocused = true }
                .accessibilityIdentifier("board-typing")
            HStack {
                Button("Cancel") { editor.typing = nil }
                    .accessibilityIdentifier("board-typing-cancel")
                Spacer()
                Button("Done") {
                    if let typing = editor.typing {
                        editor.typing = nil
                        if typing.text != words(of: typing.id) {
                            change(.text(id: typing.id, text: typing.text))
                        }
                    }
                }
                .fontWeight(.semibold)
                .accessibilityIdentifier("board-typing-done")
            }
        }
        .padding(12)
        .frame(width: 420)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14))
        .shadow(color: .black.opacity(0.12), radius: 12, y: 4)
        .tint(Theme.accent.color)
    }

    private func banner(_ text: String, id: String, @ViewBuilder action: () -> some View) -> some View {
        HStack(spacing: 12) {
            Text(text)
                .font(.subheadline.weight(.medium))
                .accessibilityIdentifier(id)
            action()
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(.regularMaterial, in: Capsule())
        .tint(Theme.accent.color)
    }

    // MARK: Drawing round the scene

    /// The board's dots (BOARD-…), 22 apart, while they're far enough
    /// apart on screen to read as dots.
    private func dots(_ context: inout GraphicsContext, size: CGSize, viewport: BoardViewport) {
        let gap = 22 * viewport.zoom
        guard gap >= 9 else { return }
        let r = max(0.8 * viewport.zoom, 0.6)
        var dots = Path()
        var x = viewport.x.truncatingRemainder(dividingBy: gap)
        if x < 0 { x += gap }
        while x < size.width {
            var y = viewport.y.truncatingRemainder(dividingBy: gap)
            if y < 0 { y += gap }
            while y < size.height {
                dots.addEllipse(in: CGRect(x: x - r, y: y - r, width: r * 2, height: r * 2))
                y += gap
            }
            x += gap
        }
        context.fill(dots, with: .style(Theme.canvasDot))
    }

    /// MOB-205, BOARD-180: the others' pointers, with their logins, at the
    /// same size whatever the zoom.
    private func cursors(_ context: inout GraphicsContext, viewport: BoardViewport) {
        for peer in machine.peers[project.id] ?? [] {
            guard let cursor = peer.cursor else { continue }
            let at = CGPoint(x: cursor.x * viewport.zoom + viewport.x, y: cursor.y * viewport.zoom + viewport.y)
            let color = Color(hex: peer.color)
            var arrow = Path()
            arrow.move(to: at)
            arrow.addLine(to: CGPoint(x: at.x, y: at.y + 17))
            arrow.addLine(to: CGPoint(x: at.x + 4.5, y: at.y + 12.5))
            arrow.addLine(to: CGPoint(x: at.x + 11.5, y: at.y + 12.5))
            arrow.closeSubpath()
            context.fill(arrow, with: .color(color))
            context.stroke(arrow, with: .color(.white), lineWidth: 1)
            let login = context.resolve(Text(peer.login).font(.system(size: 11, weight: .semibold)).foregroundStyle(.white))
            let size = login.measure(in: CGSize(width: 200, height: 20))
            let pill = CGRect(x: at.x + 12, y: at.y + 14, width: size.width + 12, height: 18)
            context.fill(Path(roundedRect: pill, cornerRadius: 9), with: .color(color))
            context.draw(login, at: CGPoint(x: pill.midX, y: pill.midY))
        }
    }

    /// What can be tapped, as accessibility elements where it's drawn, so
    /// VoiceOver reads the board and tests find what's on it.
    private func things(_ viewport: BoardViewport) -> some View {
        ForEach(Thing.all(in: drawn), id: \.id) { thing in
            let rect = thing.rect
            Color.clear
                .frame(width: max(rect.w * viewport.zoom, 1), height: max(rect.h * viewport.zoom, 1))
                .position(
                    x: (rect.x + rect.w / 2) * viewport.zoom + viewport.x,
                    y: (rect.y + rect.h / 2) * viewport.zoom + viewport.y)
                .accessibilityElement()
                .accessibilityLabel(thing.label)
                .accessibilityIdentifier(thing.id)
                .accessibilityAddTraits(thing.button ? .isButton : [])
                .accessibilityAddTraits(thing.record != nil && thing.record == editor.selected ? .isSelected : [])
                .allowsHitTesting(false)
        }
    }

    private func fetchPictures() async {
        for item in scene.items {
            guard case .shape(let shape) = item, let name = shape.image, pictures[name] == nil else { continue }
            if let data = await machine.picture(name), let picture = UIImage(data: data) {
                pictures[name] = picture
            }
        }
    }
}

extension BoardThing.Kind {
    var isCard: Bool {
        if case .card = self { true } else { false }
    }
}

/// One thing on the board as an accessibility element: its id
/// (`board-card-s-1`), what VoiceOver says, and whether a tap does
/// something. A link is one too, a small one at its middle, so a
/// long-press finds it.
private struct Thing {
    let id: String
    let rect: BoardRect
    let label: String
    let button: Bool
    /// Its record's id on the board.
    let record: String?

    init?(_ item: BoardItem) {
        switch item {
        case .card(let card):
            let status =
                switch card.status {
                case .working: "Working"
                case .waiting: "Needs you"
                default: "Done"
                }
            self.init(id: "board-card-\(card.id)", rect: card.rect, label: "\(card.title), \(status)", button: true, record: card.id)
        case .view(let view):
            self.init(id: "board-view-\(view.id)", rect: view.rect, label: "\(view.title), view", button: true, record: view.id)
        case .ticket(let chip):
            self.init(
                id: "board-ticket-\(chip.id)", rect: chip.rect, label: "\(chip.label) \(chip.title), \(chip.state)",
                button: true, record: chip.id)
        case .tile(let tile):
            self.init(id: "board-tile-\(tile.id)", rect: tile.rect, label: tile.title, button: tile.sessionId != nil, record: tile.id)
        case .note(let note):
            self.init(id: "board-note-\(note.id)", rect: note.rect, label: note.text, button: false, record: note.id)
        case .shape(let shape):
            let label = shape.shape == "image" ? "Picture" : shape.text
            self.init(id: "board-shape-\(shape.id)", rect: shape.rect, label: label, button: false, record: shape.id)
        case .frame(let frame):
            self.init(id: "board-frame-\(frame.id)", rect: frame.rect, label: "\(frame.name), frame", button: false, record: frame.id)
        case .rail(let lane):
            let counts = lane.counts.map(\.text).joined(separator: " · ")
            self.init(id: "board-rail-\(lane.id)", rect: lane.rect, label: "\(lane.name), \(counts)", button: false, record: nil)
        case .link(let link):
            guard link.line.count > 1 else { return nil }
            let middle = Self.middle(of: link.line.map(\.point))
            let label = link.labels.map(\.text).joined(separator: ", ")
            self.init(
                id: "board-link-\(link.id)", rect: BoardRect(x: middle.x - 6, y: middle.y - 6, w: 12, h: 12),
                label: label.isEmpty ? "Link" : "Link, \(label)", button: false, record: link.id)
        case .ink, .other:
            return nil
        }
    }

    private init(id: String, rect: BoardRect, label: String, button: Bool, record: String?) {
        self.id = id
        self.rect = rect
        self.label = label
        self.button = button
        self.record = record
    }

    /// Halfway along a line.
    private static func middle(of line: [CGPoint]) -> CGPoint {
        let lengths = zip(line, line.dropFirst()).map { hypot($1.x - $0.x, $1.y - $0.y) }
        var left = lengths.reduce(0, +) / 2
        for (i, length) in lengths.enumerated() {
            if left <= length, length > 0 {
                let t = left / length
                return CGPoint(x: line[i].x + (line[i + 1].x - line[i].x) * t, y: line[i].y + (line[i + 1].y - line[i].y) * t)
            }
            left -= length
        }
        return line.first ?? .zero
    }
}

extension Thing {
    /// A rail's chips are things of their own.
    static func all(in scene: BoardScene) -> [Thing] {
        scene.items.flatMap { item -> [Thing] in
            guard case .rail(let lane) = item else { return Thing(item).map { [$0] } ?? [] }
            return [Thing(item)].compactMap { $0 } + lane.chips.compactMap { Thing(.ticket($0)) }
        }
    }
}

/// MOB-205, SRV-181: the others on a server's board, each once, as their
/// initials ringed in their colour.
private struct Peers: View {
    let peers: [PresencePeer]

    var body: some View {
        let people = peers.reduce(into: [PresencePeer]()) { found, peer in
            if !found.contains(where: { $0.login == peer.login }) {
                found.append(peer)
            }
        }
        HStack(spacing: -6) {
            ForEach(people) { peer in
                Text(peer.login.prefix(1).uppercased())
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.white)
                    .frame(width: 26, height: 26)
                    .background(Color(hex: peer.color), in: Circle())
                    .overlay(Circle().stroke(Theme.canvas, lineWidth: 2))
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(people.isEmpty ? "" : "On the board: " + people.map(\.login).joined(separator: ", "))
        .accessibilityIdentifier("board-peers")
        .opacity(people.isEmpty ? 0 : 1)
    }
}

extension Color {
    /// `#rrggbb`, as presence names a person's colour; grey otherwise.
    init(hex: String) {
        let digits = UInt32(hex.trimmingCharacters(in: CharacterSet(charactersIn: "#")), radix: 16) ?? 0x8e8e93
        self.init(
            .sRGB, red: Double(digits >> 16 & 0xff) / 255, green: Double(digits >> 8 & 0xff) / 255,
            blue: Double(digits & 0xff) / 255)
    }
}
