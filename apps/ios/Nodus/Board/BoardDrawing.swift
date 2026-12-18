import NodusKit
import SwiftUI
import UIKit

/// Draws a board's scene into a `Canvas` (27 MOB-202), in board units: the
/// context is already moved and scaled to the viewport. Sizes, radii and
/// fonts are the Mac's (crates/nodus-ui-board/src/board/cards), and colour shows
/// only where it means something: a status, a project's or a note's
/// colour, ink. It's a plain board, with no motion (MOB-204).
struct BoardPainter {
    let scene: BoardScene
    /// Board pictures fetched so far, by name.
    let pictures: [String: UIImage]
    /// What a first tap picked on an iPad (MOB-207), ringed.
    let selected: String?

    func paint(_ context: inout GraphicsContext) {
        for item in scene.items {
            switch item {
            case .frame(let frame): paint(frame, &context)
            case .rail(let lane): paint(lane, &context)
            case .card(let card): paint(card, &context)
            case .view(let view): paint(view, &context)
            case .tile(let tile): paint(tile, &context)
            case .ticket(let chip): paint(chip, &context)
            case .shape(let shape): paint(shape, &context)
            case .note(let note): paint(note, &context)
            case .link(let link): paint(link, &context)
            case .ink(let ink): paint(ink, &context)
            case .other: break
            }
            if let selected, item.selectionId == selected, let rect = item.rect {
                // MOB-221: the Mac's selection ring, 2 out from its edge.
                let corner: CGFloat =
                    switch item {
                    case .frame: 24
                    case .note, .shape: 7
                    default: 16
                    }
                let ring = Path(roundedRect: rect.cgRect.insetBy(dx: -3, dy: -3), cornerRadius: corner)
                context.stroke(ring, with: .style(Theme.accent), lineWidth: 2)
            }
        }
    }

    // MARK: Words

    /// `text` in the given font and colour, wrapped to `rect`'s width and
    /// cut off at its foot.
    private func words(
        _ text: String, in rect: CGRect, size: CGFloat, weight: Font.Weight = .regular, italic: Bool = false,
        design: Font.Design = .default, color: some ShapeStyle, align: TextAlignment = .leading,
        _ context: inout GraphicsContext
    ) {
        guard !text.isEmpty, rect.width > 0, rect.height > 0 else { return }
        var font = Font.system(size: size, weight: weight, design: design)
        if italic {
            font = font.italic()
        }
        var clipped = context
        clipped.clip(to: Path(rect))
        let resolved = clipped.resolve(Text(text).font(font).foregroundStyle(color))
        switch align {
        case .center:
            let fits = resolved.measure(in: rect.size)
            let at = CGRect(
                x: rect.midX - fits.width / 2, y: rect.midY - min(fits.height, rect.height) / 2,
                width: fits.width, height: rect.height)
            clipped.draw(resolved, in: at)
        default:
            clipped.draw(resolved, in: rect)
        }
    }

    /// How tall `lines` lines of the system font `size` big are.
    private func lines(_ lines: Int, size: CGFloat, weight: UIFont.Weight = .regular) -> CGFloat {
        UIFont.systemFont(ofSize: size, weight: weight).lineHeight * CGFloat(lines)
    }

    /// How many lines `text` takes `width` wide, at most `most`.
    private func height(
        of text: String, width: CGFloat, size: CGFloat, weight: Font.Weight, most: Int, uiWeight: UIFont.Weight,
        _ context: GraphicsContext
    ) -> CGFloat {
        let resolved = context.resolve(Text(text).font(.system(size: size, weight: weight)))
        let tall = resolved.measure(in: CGSize(width: width, height: .greatestFiniteMagnitude)).height
        return min(tall, lines(most, size: size, weight: uiWeight))
    }

    private func dot(_ status: SessionStatus?, at centre: CGPoint, diameter: CGFloat, _ context: inout GraphicsContext) {
        let circle = Path(ellipseIn: CGRect(x: centre.x - diameter / 2, y: centre.y - diameter / 2, width: diameter, height: diameter))
        context.fill(circle, with: .style(statusColor(status)))
    }

    private func statusColor(_ status: SessionStatus?) -> ThemeColor {
        switch status {
        case .working: Theme.working
        case .waiting: Theme.waiting
        default: Theme.done
        }
    }

    private func symbol(_ name: String, in rect: CGRect, color: some ShapeStyle, _ context: inout GraphicsContext) {
        var image = context.resolve(Image(systemName: name))
        image.shading = .style(color)
        let size = image.size
        let scale = min(rect.width / max(size.width, 1), rect.height / max(size.height, 1))
        let fitted = CGSize(width: size.width * scale, height: size.height * scale)
        context.draw(
            image,
            in: CGRect(
                x: rect.midX - fitted.width / 2, y: rect.midY - fitted.height / 2, width: fitted.width,
                height: fitted.height))
    }

    /// A soft drop under a raised thing, as the Mac's `sm` shadow reads.
    private func lifted(_ shape: Path, _ context: inout GraphicsContext) {
        context.fill(shape.offsetBy(dx: 0, dy: 1.5), with: .color(.black.opacity(0.07)))
    }

    // MARK: Frames

    /// FRAME-001: its hue's tint and edge, its name in the header, a count
    /// pill and a status dot (BOARD-083).
    private func paint(_ frame: BoardFrame, _ context: inout GraphicsContext) {
        let hue = Theme.frame(frame.color)
        let rect = frame.rect.cgRect
        let box = Path(roundedRect: rect, cornerRadius: 22)
        context.fill(box, with: .color(hue.with(alpha: 0.06)))
        context.stroke(box, with: .color(hue.with(alpha: 0.3)), lineWidth: 1.5)
        let header = CGRect(x: rect.minX + 18, y: rect.minY, width: rect.width - 36, height: 44)
        let name = frame.name.isEmpty ? "Frame" : frame.name
        let nameSize = context.resolve(Text(name).font(.system(size: 13, weight: .semibold))).measure(in: header.size)
        words(
            name, in: CGRect(x: header.minX, y: header.midY - nameSize.height / 2, width: header.width - 60, height: nameSize.height),
            size: 13, weight: .semibold, color: hue.color, &context)
        var x = header.minX + min(nameSize.width, header.width - 60) + 8
        if frame.count > 0 {
            let count = "\(frame.count)"
            let width = context.resolve(Text(count).font(.system(size: 11, weight: .medium))).measure(in: header.size).width + 12
            let pill = CGRect(x: x, y: header.midY - 9, width: width, height: 18)
            context.fill(Path(roundedRect: pill, cornerRadius: 9), with: .color(hue.with(alpha: 0.14)))
            words(count, in: pill, size: 11, weight: .medium, color: hue.color, align: .center, &context)
            x += width + 8
        }
        if let status = frame.status {
            dot(status, at: CGPoint(x: x + 4, y: header.midY), diameter: 8, &context)
        }
    }

    // MARK: Rails

    /// RAIL-020…RAIL-048: the lane, its name, its chips and places where
    /// the diagram puts them, the needs' arrows under them, and its footer.
    private func paint(_ lane: BoardLane, _ context: inout GraphicsContext) {
        let rect = lane.rect.cgRect
        context.fill(Path(roundedRect: rect, cornerRadius: 16), with: .style(Theme.sunken))
        words(
            lane.name, in: CGRect(x: rect.minX + 14, y: rect.minY + 18, width: rect.width - 28, height: lines(1, size: 14, weight: .semibold)),
            size: 14, weight: .semibold, color: Theme.text, &context)
        for arrow in lane.arrows {
            var line = Path()
            line.addLines(arrow.line.map(\.point))
            let style = StrokeStyle(lineWidth: arrow.width, lineCap: .butt, lineJoin: .round, dash: arrow.brain ? [4, 3] : [])
            let color = arrow.brain ? Theme.shapeEdges[5] : Theme.text3
            context.stroke(line, with: .style(color), style: style)
            var head = Path()
            head.addLines(arrow.head.map(\.point))
            head.closeSubpath()
            context.fill(head, with: .style(color))
        }
        for place in lane.places {
            let pill = Path(roundedRect: place.rect.cgRect, cornerRadius: place.rect.h / 2)
            context.stroke(pill, with: .style(Theme.borderStrong), lineWidth: 1)
            words(place.label, in: place.rect.cgRect, size: 10, weight: .medium, color: Theme.text3, align: .center, &context)
        }
        for chip in lane.chips {
            paint(chip, &context)
        }
        // RAIL-025: the counts, and a paused rail's or a waiting one's words.
        let footer = CGRect(x: rect.minX + 14, y: rect.maxY - 28, width: rect.width - 28, height: lines(1, size: 11))
        var said = Text("")
        for (i, part) in lane.counts.enumerated() {
            if i > 0 {
                said = said + Text(" · ").foregroundStyle(Theme.text3)
            }
            said = said + Text(part.text).foregroundStyle(part.needsYou == true ? Theme.waiting : Theme.text2)
        }
        if let line = lane.footer {
            said = said + Text(" · ").foregroundStyle(Theme.text3)
                + Text(line.text).foregroundStyle(line.waiting == true ? Theme.waiting : Theme.text2)
        }
        var clipped = context
        clipped.clip(to: Path(footer))
        clipped.draw(said.font(.system(size: 11)), in: footer)
    }

    /// RAIL-044: a ticket's chip: its stub with its ID and status mark, the
    /// perforation, and its title in two lines.
    private func paint(_ chip: BoardChip, _ context: inout GraphicsContext) {
        let rect = chip.rect.cgRect
        let body = Path(roundedRect: rect, cornerRadius: 8)
        lifted(body, &context)
        context.fill(body, with: .style(Theme.elevated))
        if chip.needsYou == true {
            context.stroke(body, with: .color(Theme.waiting.color.opacity(0.45)), lineWidth: 1)
        }
        let stub: CGFloat = 44
        words(
            chip.label, in: CGRect(x: rect.minX, y: rect.minY + 6, width: stub, height: lines(1, size: 11, weight: .semibold)),
            size: 11, weight: .semibold, color: Theme.text2, align: .center, &context)
        mark(chip.status, at: CGPoint(x: rect.minX + stub / 2, y: rect.minY + 31), &context)
        var perforation = Path()
        perforation.move(to: CGPoint(x: rect.minX + stub, y: rect.minY + 6))
        perforation.addLine(to: CGPoint(x: rect.minX + stub, y: rect.minY + 38))
        context.stroke(perforation, with: .style(Theme.border), style: StrokeStyle(lineWidth: 1, dash: [2, 2]))
        let title = CGRect(
            x: rect.minX + stub + 8, y: rect.minY + 5, width: rect.width - stub - 16, height: min(rect.height - 8, lines(2, size: 12)))
        words(chip.title, in: title, size: 12, color: Theme.text, &context)
    }

    /// A ticket's status mark (RAIL-045): waiting a ring, working and
    /// needing you their dots, checking an accent ring, done a check.
    private func mark(_ status: NodusKit.TicketStatus, at centre: CGPoint, _ context: inout GraphicsContext) {
        let r: CGFloat = 4
        let circle = Path(ellipseIn: CGRect(x: centre.x - r, y: centre.y - r, width: r * 2, height: r * 2))
        switch status {
        case .working: context.fill(circle, with: .style(Theme.working))
        case .needsYou: context.fill(circle, with: .style(Theme.waiting))
        case .checking: context.stroke(circle, with: .style(Theme.accent), lineWidth: 1.5)
        case .done:
            symbol("checkmark", in: CGRect(x: centre.x - 5, y: centre.y - 5, width: 10, height: 10), color: Theme.done, &context)
        default: context.stroke(circle, with: .style(Theme.text3), lineWidth: 1.25)
        }
    }

    // MARK: Cards

    /// CARD-001, CARD-026: its status dot (a terminal's glyph), its title
    /// in two lines, and its preview in four; a waiting card's ring.
    private func paint(_ card: BoardCard, _ context: inout GraphicsContext) {
        let rect = card.rect.cgRect
        let body = Path(roundedRect: rect, cornerRadius: 14)
        lifted(body, &context)
        context.fill(body, with: .style(Theme.elevated))
        context.stroke(body, with: .style(Theme.border), lineWidth: 0.5)
        if card.status == .waiting {
            context.stroke(body, with: .color(Theme.waiting.color.opacity(0.45)), lineWidth: 1)
        }
        let inner = rect.inset(by: UIEdgeInsets(top: 14, left: 16, bottom: 11, right: 16))
        if card.terminal {
            symbol("terminal", in: CGRect(x: inner.minX - 2, y: inner.minY + 2, width: 14, height: 14), color: Theme.text2, &context)
        } else {
            dot(card.status, at: CGPoint(x: inner.minX + 5, y: inner.minY + 10), diameter: 10, &context)
        }
        var titleX = inner.minX + 19
        if card.coordinator == true {
            symbol("person.3", in: CGRect(x: titleX, y: inner.minY + 2, width: 18, height: 14), color: Theme.text2, &context)
            titleX += 22
        }
        let titleWidth = inner.maxX - titleX
        let titleHeight = height(of: card.title, width: titleWidth, size: 15, weight: .semibold, most: 2, uiWeight: .semibold, context)
        words(
            card.title, in: CGRect(x: titleX, y: inner.minY, width: titleWidth, height: titleHeight),
            size: 15, weight: .semibold, color: Theme.text, &context)
        let top = inner.minY + max(titleHeight, 20) + 8
        let preview = CGRect(
            x: inner.minX, y: top, width: inner.width, height: min(inner.maxY - top, lines(card.expanded ? 16 : 4, size: 12)))
        let (color, italic, design): (ThemeColor, Bool, Font.Design) =
            switch card.previewKind {
            case "prompt": (Theme.text2, true, .default)
            case "empty": (Theme.text3, false, .default)
            case "path": (Theme.text2, false, .monospaced)
            default: (Theme.text2, false, .default)
            }
        words(
            card.preview, in: preview, size: card.previewKind == "path" ? 11 : 12, italic: italic, design: design,
            color: color, &context)
    }

    // MARK: Views and tiles

    /// MOB-202: a view's tile: its caption (its brain's dot, or the
    /// views' glyph, and its title) over a quiet panel with its glyph.
    private func paint(_ view: BoardViewTile, _ context: inout GraphicsContext) {
        let rect = view.rect.cgRect
        let body = Path(roundedRect: rect, cornerRadius: 14)
        lifted(body, &context)
        context.fill(body, with: .style(Theme.elevated))
        context.stroke(body, with: .style(Theme.border), lineWidth: 0.5)
        let caption = CGRect(x: rect.minX + 12, y: rect.minY, width: rect.width - 24, height: 28)
        if let status = view.status {
            dot(status, at: CGPoint(x: caption.minX + 4, y: caption.midY), diameter: 8, &context)
        } else {
            symbol("rectangle.3.group", in: CGRect(x: caption.minX - 1, y: caption.midY - 6, width: 12, height: 12), color: Theme.text3, &context)
        }
        words(
            view.title, in: CGRect(x: caption.minX + 16, y: caption.midY - lines(1, size: 12, weight: .medium) / 2, width: caption.width - 16, height: lines(1, size: 12, weight: .medium)),
            size: 12, weight: .medium, color: Theme.text, &context)
        let panel = CGRect(x: rect.minX + 6, y: rect.minY + 28, width: rect.width - 12, height: rect.height - 34)
        context.fill(Path(roundedRect: panel, cornerRadius: 10), with: .style(Theme.sunken))
        let side = min(panel.width, panel.height) * 0.28
        symbol("chart.bar.doc.horizontal", in: CGRect(x: panel.midX - side / 2, y: panel.midY - side / 2, width: side, height: side), color: Theme.text3, &context)
    }

    /// MOB-203: a doc, goal, scheduled action or consultant, as a plain
    /// tile with its glyph and title, and a goal's progress.
    private func paint(_ tile: BoardTile, _ context: inout GraphicsContext) {
        let rect = tile.rect.cgRect
        let body = Path(roundedRect: rect, cornerRadius: 14)
        lifted(body, &context)
        context.fill(body, with: .style(Theme.elevated))
        context.stroke(body, with: .style(Theme.border), lineWidth: 0.5)
        let glyph =
            switch tile.tile {
            case "doc": "doc.text"
            case "goal": "target"
            case "schedule": "clock"
            case "consultant": "person.crop.circle"
            default: "square"
            }
        let inner = rect.insetBy(dx: 16, dy: 14)
        symbol(glyph, in: CGRect(x: inner.minX, y: inner.minY, width: 18, height: 18), color: Theme.text2, &context)
        let titleHeight = height(of: tile.title, width: inner.width - 26, size: 15, weight: .semibold, most: 2, uiWeight: .semibold, context)
        words(
            tile.title, in: CGRect(x: inner.minX + 26, y: inner.minY, width: inner.width - 26, height: titleHeight),
            size: 15, weight: .semibold, color: Theme.text, &context)
        if let detail = tile.detail {
            let top = inner.minY + max(titleHeight, 20) + 8
            words(
                detail, in: CGRect(x: inner.minX, y: top, width: inner.width, height: min(inner.maxY - top, lines(3, size: 12))),
                size: 12, color: Theme.text2, &context)
        }
        if tile.tile == "goal", let percent = tile.detail.flatMap({ Double($0.dropLast()) }) {
            let bar = CGRect(x: inner.minX, y: inner.maxY - 6, width: inner.width, height: 6)
            context.fill(Path(roundedRect: bar, cornerRadius: 3), with: .style(Theme.separator))
            var done = bar
            done.size.width = bar.width * min(max(percent / 100, 0), 1)
            context.fill(Path(roundedRect: done, cornerRadius: 3), with: .style(Theme.accent))
        }
    }

    // MARK: Shapes and notes

    /// Spec 14: its outline, filled with its colour's tint and edged, and
    /// its words; a picture, fitted in its box with rounded corners.
    private func paint(_ shape: BoardShape, _ context: inout GraphicsContext) {
        let rect = shape.rect.cgRect
        if shape.shape == "image" {
            let frame = Path(roundedRect: rect, cornerRadius: 8)
            guard let name = shape.image, let picture = pictures[name] else {
                context.fill(frame, with: .style(Theme.sunken))
                let side = min(rect.width, rect.height) * 0.3
                symbol("photo", in: CGRect(x: rect.midX - side / 2, y: rect.midY - side / 2, width: side, height: side), color: Theme.text3, &context)
                return
            }
            let scale = min(rect.width / picture.size.width, rect.height / picture.size.height)
            let fitted = CGRect(
                x: rect.midX - picture.size.width * scale / 2, y: rect.midY - picture.size.height * scale / 2,
                width: picture.size.width * scale, height: picture.size.height * scale)
            var clipped = context
            clipped.clip(to: Path(roundedRect: fitted, cornerRadius: 8))
            clipped.draw(Image(uiImage: picture), in: fitted)
            return
        }
        let i = Theme.shapeIndex(shape.color)
        if shape.shape != "text" {
            var outline = Path()
            outline.addLines(shape.outline.map(\.point))
            outline.closeSubpath()
            if shape.fill != "none" {
                context.fill(outline, with: .style(Theme.shapeFills[i]))
            }
            if shape.edge != "none" {
                let style = StrokeStyle(lineWidth: 2, lineJoin: .round, dash: shape.edge == "dashed" ? [6, 5] : [])
                context.stroke(outline, with: .style(Theme.shapeEdges[i]), style: style)
                if let lid = shape.lid {
                    var front = Path()
                    front.addLines(lid.map(\.point))
                    context.stroke(front, with: .style(Theme.shapeEdges[i]), style: style)
                }
            }
        }
        let text = shape.shape == "text"
        let size: CGFloat =
            switch shape.textSize {
            case "s": text ? 14 : 13
            case "l": text ? 24 : 20
            default: text ? 18 : 15
            }
        words(
            shape.text, in: shape.words.cgRect, size: size, weight: shape.bold ? .semibold : .regular,
            color: text ? Theme.shapeWords[i] : Theme.text, align: text ? .leading : .center, &context)
    }

    /// A sticky note: its paper, its words, and a sticker turned 3° on its
    /// card (NOTEUI-033).
    private func paint(_ note: BoardNote, _ context: inout GraphicsContext) {
        let rect = note.rect.cgRect
        var paper = context
        if note.sticker == true {
            paper.translateBy(x: rect.midX, y: rect.midY)
            paper.rotate(by: .degrees(3))
            paper.translateBy(x: -rect.midX, y: -rect.midY)
        }
        let sheet = Path(roundedRect: rect, cornerRadius: 4)
        lifted(sheet, &paper)
        paper.fill(sheet, with: .style(Theme.paper(note.color)))
        if note.sticker == true {
            words(note.text, in: rect.insetBy(dx: 8, dy: 6), size: 11, weight: .medium, color: Theme.noteInk, &paper)
            return
        }
        let byClaude: CGFloat = note.byClaude == true ? 22 : 0
        words(
            note.text, in: rect.inset(by: UIEdgeInsets(top: 16, left: 18, bottom: 18 + byClaude, right: 18)),
            size: 15, color: Theme.noteInk, &paper)
        if note.byClaude == true {
            symbol("sparkles", in: CGRect(x: rect.minX + 18, y: rect.maxY - 32, width: 14, height: 14), color: Theme.sparkle, &paper)
        }
    }

    // MARK: Links and ink

    /// LINK-001: its line, its ends' marks, and its labels on pills.
    private func paint(_ link: BoardLink, _ context: inout GraphicsContext) {
        let color = Theme.linkLine(link.color)
        var line = Path()
        line.addLines(link.line.map(\.point))
        context.stroke(
            line, with: .style(color),
            style: StrokeStyle(lineWidth: link.width, lineCap: .round, lineJoin: .round, dash: link.dashed ? [6, 4] : []))
        for head in link.heads {
            let points = head.points.map(\.point)
            switch head.mark {
            case "arrow":
                var tri = Path()
                tri.addLines(points)
                tri.closeSubpath()
                context.fill(tri, with: .style(color))
            case "dot":
                let r = head.r ?? 4
                guard let c = points.first else { continue }
                context.fill(Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)), with: .style(color))
            default:
                var stroke = Path()
                stroke.addLines(points)
                context.stroke(
                    stroke, with: .style(color),
                    style: StrokeStyle(lineWidth: head.width ?? link.width, lineCap: .round, lineJoin: .round))
            }
        }
        for label in link.labels {
            let resolved = context.resolve(Text(label.text).font(.system(size: 13, weight: .medium)).foregroundStyle(Theme.text2))
            let size = resolved.measure(in: CGSize(width: 400, height: 22))
            let pill = CGRect(x: label.at.point.x - size.width / 2 - 10, y: label.at.point.y - 11, width: size.width + 20, height: 22)
            context.fill(Path(roundedRect: pill, cornerRadius: 11), with: .style(Theme.elevated))
            context.draw(resolved, at: CGPoint(x: pill.midX, y: pill.midY))
        }
    }

    /// INK-…: a mark's path, round at its ends; a label's words.
    private func paint(_ ink: BoardInk, _ context: inout GraphicsContext) {
        let color = Theme.ink(ink.color)
        if ink.ink == "text" {
            guard let text = ink.text, let at = ink.at?.point else { return }
            let resolved = context.resolve(
                Text(text).font(.system(size: ink.font ?? 16, weight: .semibold)).foregroundStyle(color))
            context.draw(resolved, at: at, anchor: .topLeading)
            return
        }
        var path = Path()
        for step in ink.path {
            switch step.op {
            case "move": path.move(to: step.to.point)
            case "quad": path.addQuadCurve(to: step.to.point, control: step.control?.point ?? step.to.point)
            default: path.addLine(to: step.to.point)
            }
        }
        context.stroke(path, with: .style(color), style: StrokeStyle(lineWidth: ink.width, lineCap: .round, lineJoin: .round))
    }
}

extension RGBA {
    /// The same hue, `alpha` opaque.
    func with(alpha: Double) -> Color {
        Color(.sRGB, red: Double(red) / 255, green: Double(green) / 255, blue: Double(blue) / 255, opacity: alpha)
    }

    var color: Color { with(alpha: alpha) }
}

extension BoardItem {
    /// What a tap on it picks (MOB-207, MOB-221): its own id; none for
    /// what a tap doesn't take, a sticker riding on its card among them.
    var selectionId: String? {
        switch self {
        case .card(let card): card.id
        case .view(let view): view.id
        case .tile(let tile): tile.id
        case .ticket(let chip): chip.id
        case .note(let note): note.sticker == true ? nil : note.id
        case .shape(let shape): shape.id
        case .frame(let frame): frame.id
        default: nil
        }
    }
}
