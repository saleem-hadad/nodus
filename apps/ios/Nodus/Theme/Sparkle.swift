import SwiftUI

/// Claude's sparkle, the app's mark (27 MOB-195, spec 15): the Mac's
/// `ai::sparkle` and theme.css's `.nodus-sparkle`, stroked 2 of its 24 units
/// wide. Still unless it `twinkles`, which is for while Claude works.
struct Sparkle: View {
    var size: CGFloat = 14
    var color: ThemeColor = Theme.sparkle
    var twinkles = false

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var half = false

    var body: some View {
        let on = twinkles && !reduceMotion && half
        SparkleShape()
            .stroke(color, style: StrokeStyle(lineWidth: size / 12, lineCap: .round, lineJoin: .round))
            .frame(width: size, height: size)
            // `sparkle-twinkle`: 1.6s ease-in-out; halfway, 55% opaque,
            // 82% big and turned 12°.
            .opacity(on ? 0.55 : 1)
            .scaleEffect(on ? 0.82 : 1)
            .rotationEffect(.degrees(on ? 12 : 0))
            .animation(twinkles ? .easeInOut(duration: 0.8).repeatForever(autoreverses: true) : .default, value: half)
            .onAppear { half = twinkles }
            .onChange(of: twinkles) { half = twinkles }
            .accessibilityHidden(true)
    }
}

/// Lucide's `sparkles` in its 24-unit square, fitted to the rect: a
/// four-pointed star with round tips, a plus at its top right and a dot at
/// its bottom left.
struct SparkleShape: Shape {
    func path(in rect: CGRect) -> Path {
        let unit = min(rect.width, rect.height) / 24
        var pen = Pen(origin: CGPoint(x: rect.midX - 12 * unit, y: rect.midY - 12 * unit), unit: unit)
        // M11.017 2.814 a1 1 0 0 1 1.966 0 l1.051 5.558 a2 2 0 0 0 1.594 1.594 …z
        pen.move(to: 11.017, 2.814)
        for (dx, dy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
            // A tip, then the side to the inner corner, the corner, and the
            // side to the next tip, turning clockwise.
            let tip = dx == dy ? (1.966 * dx, 0.0) : (0.0, 1.966 * dy)
            let side = dx == dy ? (1.051 * dx, 5.558 * dy) : (5.558 * dx, 1.051 * dy)
            let corner = (1.594 * dx, 1.594 * dy)
            let next = dx == dy ? (5.558 * dx, 1.051 * dy) : (1.051 * dx, 5.558 * dy)
            pen.arc(by: tip.0, tip.1, radius: 1, clockwise: true)
            pen.line(by: side.0, side.1)
            pen.arc(by: corner.0, corner.1, radius: 2, clockwise: false)
            pen.line(by: next.0, next.1)
        }
        pen.path.closeSubpath()
        // M20 2v4  M22 4h-4
        pen.move(to: 20, 2)
        pen.line(by: 0, 4)
        pen.move(to: 22, 4)
        pen.line(by: -4, 0)
        // <circle cx=4 cy=20 r=2>
        pen.path.addEllipse(in: CGRect(x: pen.origin.x + 2 * unit, y: pen.origin.y + 18 * unit, width: 4 * unit, height: 4 * unit))
        return pen.path
    }

    /// Draws SVG's relative moves in the 24-unit square.
    private struct Pen {
        let origin: CGPoint
        let unit: CGFloat
        var path = Path()
        var at = CGPoint.zero

        init(origin: CGPoint, unit: CGFloat) {
            self.origin = origin
            self.unit = unit
        }

        func point(_ p: CGPoint) -> CGPoint {
            CGPoint(x: origin.x + p.x * unit, y: origin.y + p.y * unit)
        }

        mutating func move(to x: CGFloat, _ y: CGFloat) {
            at = CGPoint(x: x, y: y)
            path.move(to: point(at))
        }

        mutating func line(by dx: CGFloat, _ dy: CGFloat) {
            at = CGPoint(x: at.x + dx, y: at.y + dy)
            path.addLine(to: point(at))
        }

        /// SVG's `a r r 0 0 sweep dx dy`, the short way round: clockwise on
        /// screen when `sweep` is 1.
        mutating func arc(by dx: CGFloat, _ dy: CGFloat, radius: CGFloat, clockwise: Bool) {
            let end = CGPoint(x: at.x + dx, y: at.y + dy)
            let half = hypot(dx, dy) / 2
            let r = max(radius, half)
            // The centre sits off the chord's middle, on the side that makes
            // the short arc turn the asked way.
            let away = sqrt(max(r * r - half * half, 0)) / (2 * half)
            let side: CGFloat = clockwise ? 1 : -1
            let centre = CGPoint(x: (at.x + end.x) / 2 - side * dy * away, y: (at.y + end.y) / 2 + side * dx * away)
            let start = atan2(at.y - centre.y, at.x - centre.x)
            var turn = atan2(end.y - centre.y, end.x - centre.x) - start
            if clockwise, turn < 0 { turn += 2 * .pi }
            if !clockwise, turn > 0 { turn -= 2 * .pi }
            path.addRelativeArc(
                center: point(centre), radius: r * unit, startAngle: .radians(start), delta: .radians(turn))
            at = end
        }
    }
}

#Preview {
    HStack(spacing: 24) {
        Sparkle(size: 14)
        Sparkle(size: 28)
        Sparkle(size: 56, twinkles: true)
    }
    .padding()
}
