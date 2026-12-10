import SwiftUI

/// The dots (MOTION-039): a 3×3 grid of dots, a light lapping its ring of
/// eight outer dots with the centre at rest, each dot as bright as it is
/// near the light. With Reduce Motion they stand still.
struct Dots: View {
    var size: CGFloat = 12
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// The outer dots, clockwise from the top left, as (column, row).
    private static let ring = [(0, 0), (1, 0), (2, 0), (2, 1), (2, 2), (1, 2), (0, 2), (0, 1)]
    /// One lap.
    private static let lap = 1.2

    var body: some View {
        if reduceMotion {
            grid(at: nil)
        } else {
            TimelineView(.animation(minimumInterval: 1 / 30)) { context in
                let laps = context.date.timeIntervalSinceReferenceDate / Self.lap
                grid(at: (laps - laps.rounded(.down)) * 8)
            }
        }
    }

    /// The grid with the light at `light` places round the ring (0…8).
    private func grid(at light: Double?) -> some View {
        let dot = size / 5
        let gap = (size - 3 * dot) / 2
        return Canvas { context, _ in
            for row in 0..<3 {
                for column in 0..<3 {
                    let place = Self.ring.firstIndex { $0 == (column, row) }
                    let lit = brightness(place: place, light: light)
                    let rect = CGRect(
                        x: CGFloat(column) * (dot + gap), y: CGFloat(row) * (dot + gap), width: dot, height: dot)
                    context.fill(Path(ellipseIn: rect), with: .style(Theme.text2.opacity(0.25 + 0.75 * lit)))
                }
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    private func brightness(place: Int?, light: Double?) -> Double {
        guard let place, let light else { return 0.2 }
        let apart = abs(Double(place) - light)
        let around = min(apart, 8 - apart)
        return max(0, 1 - around / 2.5)
    }
}

/// Under the last row while Claude works (27 MOB-124, CHAT-019): the dots,
/// what Claude is doing, and the turn's time when the phone saw it start.
/// While Claude waits on the user, a red dot and `Claude needs you`.
struct WorkingLine: View {
    let waiting: Bool
    let doing: String
    let since: Date?

    var body: some View {
        HStack(spacing: 8) {
            if waiting {
                Circle().fill(Theme.waiting).frame(width: 8, height: 8)
                    .frame(width: 12)
                Text("Claude needs you")
                    .foregroundStyle(Theme.text2)
            } else {
                Dots(size: 12)
                Text(doing)
                    .foregroundStyle(Theme.text2)
                    .lineLimit(1)
                if let since {
                    TimelineView(.periodic(from: .now, by: 1)) { context in
                        Text(ChatWords.took(context.date.timeIntervalSince(since)))
                            .foregroundStyle(Theme.text3)
                            .monospacedDigit()
                    }
                }
            }
        }
        .font(.footnote)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("chat-working")
    }
}
