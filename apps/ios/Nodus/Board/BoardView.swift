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
    @State private var selected: String?
    @State private var page: OpenPage?
    /// A ticket with no session yet, tapped (MOB-182).
    @State private var unstarted: BoardChip?
    @State private var pictures: [String: UIImage] = [:]
    /// When the phone last said where it is (MOB-206).
    @State private var said = Date.distantPast

    private static let iPad = UIDevice.current.userInterfaceIdiom == .pad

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
                    BoardPainter(scene: scene, pictures: pictures, selected: selected).paint(&board)
                    cursors(&context, viewport: shown)
                }
                .accessibilityElement()
                .accessibilityLabel("Board")
                .accessibilityIdentifier("board")
                things(shown)
                if scene.items.isEmpty {
                    Text("Nothing on this board yet")
                        .foregroundStyle(Theme.text2)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .allowsHitTesting(false)
                }
            }
            .contentShape(Rectangle())
            .gesture(panAndPinch(shown))
            .simultaneousGesture(SpatialTapGesture().onEnded { tap(at: $0.location, viewport: shown) })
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
    }

    // MARK: Moving the board

    /// A drag pans; a pinch zooms about where the fingers came down,
    /// within the Mac's range; both at once do both (MOB-200).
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

    // MARK: Taps

    /// MOB-207: what a tap at `location` lands on, the topmost first. A
    /// note or shape over a card takes the tap, and does nothing with it.
    private func tap(at location: CGPoint, viewport: BoardViewport) {
        let point = CGPoint(x: (location.x - viewport.x) / viewport.zoom, y: (location.y - viewport.y) / viewport.zoom)
        let hit = scene.items.reversed().lazy.compactMap { item -> Tapped? in
            switch item {
            case .rail(let lane):
                guard lane.rect.cgRect.contains(point) else { return nil }
                return lane.chips.first { $0.rect.cgRect.contains(point) }.map(Tapped.ticket) ?? .nothing
            case .frame, .link, .ink, .other:
                return nil
            default:
                guard let rect = item.rect, rect.cgRect.contains(point) else { return nil }
                return Tapped(item)
            }
        }.first
        guard let hit, let id = hit.id else {
            selected = nil
            return
        }
        // On an iPad the first tap selects, and a tap on what's selected
        // opens it (MOB-221).
        if Self.iPad, selected != id {
            selected = id
            return
        }
        open(hit)
    }

    private func open(_ tapped: Tapped) {
        switch tapped {
        case .card(let card):
            openChat(ChatRef(machine: machine.id, project: project.id, session: card.id))
        case .view(let view):
            page = OpenPage(viewId: view.id, title: view.title, project: project.id)
        case .ticket(let chip):
            if let session = chip.sessionId {
                openChat(ChatRef(machine: machine.id, project: project.id, session: session))
            } else {
                unstarted = chip
            }
        case .tile(let tile):
            if let session = tile.sessionId {
                openChat(ChatRef(machine: machine.id, project: project.id, session: session))
            }
        case .nothing:
            break
        }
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
        ForEach(Thing.all(in: scene), id: \.id) { thing in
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

/// What a tap landed on (MOB-207).
private enum Tapped {
    case card(BoardCard)
    case view(BoardViewTile)
    case ticket(BoardChip)
    case tile(BoardTile)
    /// Something that takes the tap and does nothing with it.
    case nothing

    init(_ item: BoardItem) {
        switch item {
        case .card(let card): self = .card(card)
        case .view(let view): self = .view(view)
        case .ticket(let chip): self = .ticket(chip)
        case .tile(let tile): self = .tile(tile)
        default: self = .nothing
        }
    }

    var id: String? {
        switch self {
        case .card(let card): card.id
        case .view(let view): view.id
        case .ticket(let chip): chip.id
        case .tile(let tile): tile.id
        case .nothing: nil
        }
    }
}

/// One thing on the board as an accessibility element: its id
/// (`board-card-s-1`), what VoiceOver says, and whether a tap does
/// something.
private struct Thing {
    let id: String
    let rect: BoardRect
    let label: String
    let button: Bool

    init?(_ item: BoardItem) {
        switch item {
        case .card(let card):
            let status =
                switch card.status {
                case .working: "Working"
                case .waiting: "Needs you"
                default: "Done"
                }
            self.init(id: "board-card-\(card.id)", rect: card.rect, label: "\(card.title), \(status)", button: true)
        case .view(let view):
            self.init(id: "board-view-\(view.id)", rect: view.rect, label: "\(view.title), view", button: true)
        case .ticket(let chip):
            self.init(id: "board-ticket-\(chip.id)", rect: chip.rect, label: "\(chip.label) \(chip.title), \(chip.state)", button: true)
        case .tile(let tile):
            self.init(id: "board-tile-\(tile.id)", rect: tile.rect, label: tile.title, button: tile.sessionId != nil)
        case .note(let note):
            self.init(id: "board-note-\(note.id)", rect: note.rect, label: note.text, button: false)
        case .shape(let shape):
            let label = shape.shape == "image" ? "Picture" : shape.text
            self.init(id: "board-shape-\(shape.id)", rect: shape.rect, label: label, button: false)
        case .frame(let frame):
            self.init(id: "board-frame-\(frame.id)", rect: frame.rect, label: "\(frame.name), frame", button: false)
        case .rail(let lane):
            let counts = lane.counts.map(\.text).joined(separator: " · ")
            self.init(id: "board-rail-\(lane.id)", rect: lane.rect, label: "\(lane.name), \(counts)", button: false)
        case .link, .ink, .other:
            return nil
        }
    }

    private init(id: String, rect: BoardRect, label: String, button: Bool) {
        self.id = id
        self.rect = rect
        self.label = label
        self.button = button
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
