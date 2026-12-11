import Foundation
import NodusKit
import SwiftUI

/// One row of What needs you (27 MOB-104): a need, on its machine.
@MainActor
struct NeedRow: Identifiable {
    let machine: MachineModel
    let need: Need

    nonisolated var id: String {
        [machine.id, need.kind.rawValue, need.projectId, need.sessionId ?? "", need.ticketId ?? "", need.viewId ?? ""]
            .joined(separator: "|")
    }

    var project: Project? {
        machine.project(need.projectId)
    }

    var ref: ProjectRef {
        ProjectRef(machine: machine.id, project: need.projectId)
    }

    /// The session it opens (MOB-120): the one waiting, or that put up the
    /// form, or a ticket's or a view's last session.
    var chat: ChatRef? {
        need.sessionId.map { ChatRef(machine: machine.id, project: need.projectId, session: $0) }
    }

    /// The ticket it's about, to settle from its row (MOB-107): named `T-41`
    /// as its rail has it, else as its title starts.
    var ticket: TicketSettler.Ticket? {
        guard need.kind == .ticket, let id = need.ticketId else { return nil }
        let onRail = machine.rails(of: need.projectId)?.lazy.flatMap(\.tickets).first { $0.id == id }
        let first = need.title.split(separator: " ").first.map(String.init)
        let label = onRail?.label ?? first.flatMap { $0.hasPrefix("T-") ? $0 : nil } ?? "it"
        return .init(id: id, label: label, machine: machine, project: need.projectId)
    }

    /// The test's name for it: its project and what it's about.
    var testID: String {
        "need-\(need.projectId)-\(need.sessionId ?? need.ticketId ?? need.viewId ?? need.title)"
    }

    /// Every machine's rows, longest waiting first (MOB-103): by when each
    /// began, then in the machines' order, then each machine's own.
    static func all(_ machines: [(MachineModel, [Need])]) -> [NeedRow] {
        machines.enumerated()
            .flatMap { m, pair in pair.1.enumerated().map { n, need in (m, n, NeedRow(machine: pair.0, need: need)) } }
            .sorted { a, b in
                (a.2.need.since, a.0, a.1) < (b.2.need.since, b.0, b.1)
            }
            .map(\.2)
    }
}

/// A Claude session working now (MOB-109), on its machine.
@MainActor
struct WorkingRow: Identifiable {
    let machine: MachineModel
    let project: Project
    let card: SessionCard
    /// When its turn began, if the phone saw it begin.
    let since: Date?

    nonisolated var id: String {
        "\(machine.id)|\(card.sessionId)"
    }

    var ref: ProjectRef {
        ProjectRef(machine: machine.id, project: project.id)
    }

    var chat: ChatRef? {
        ChatRef(machine: machine.id, project: project.id, session: card.sessionId)
    }
}

/// Why a row needs you (MOB-105).
enum Reason {
    static func of(_ need: Need) -> String {
        switch need.kind {
        case .waiting: "Waiting on you"
        case .form: need.viewId == nil ? "A form to fill in" : "A page to answer"
        case .view: "Its Claude needs you"
        default: "Needs you"
        }
    }
}

/// How long something has waited, or worked (MOB-104): `now`, `4m`, `2h`,
/// then `Yesterday`, `3d`, and the day after a week (`3 Dec`).
enum Waited {
    static func text(since: Date, now: Date = .now, calendar: Calendar = .current, locale: Locale = .current)
        -> String
    {
        let seconds = now.timeIntervalSince(since)
        if seconds < 60 {
            return "now"
        }
        if seconds < 60 * 60 {
            return "\(Int(seconds / 60))m"
        }
        if seconds < 24 * 60 * 60 {
            return "\(Int(seconds / 3600))h"
        }
        let days =
            calendar.dateComponents([.day], from: calendar.startOfDay(for: since), to: calendar.startOfDay(for: now))
            .day ?? 0
        if days <= 1 {
            return "Yesterday"
        }
        if days < 7 {
            return "\(days)d"
        }
        var style = Date.FormatStyle(locale: locale, calendar: calendar).day().month(.abbreviated)
        style.timeZone = calendar.timeZone
        return since.formatted(style)
    }

    /// From a machine's time, in ms since the epoch.
    static func text(sinceMs: Double, now: Date = .now) -> String {
        text(since: Date(timeIntervalSince1970: sinceMs / 1000), now: now)
    }
}

/// A row of What needs you: the card's or thing's title, the project's
/// colour and name with the reason, and how long it's waited (MOB-104).
struct NeedRowView: View {
    let row: NeedRow

    var body: some View {
        HomeRow(
            title: row.need.title,
            color: row.project.map { Theme.folder($0.color) },
            detail: "\(row.need.projectName) · \(Reason.of(row.need))",
            time: { now in Waited.text(sinceMs: row.need.since, now: now) }
        )
        // As it last was, dimmed, while its machine is away (MOB-111).
        .opacity(row.machine.away ? 0.5 : 1)
        .accessibilityIdentifier(row.testID)
    }
}

/// A row of Working now: the session's title, its project's colour and
/// name with Claude's last words, and how long its turn has run, when the
/// phone saw it begin (MOB-109).
struct WorkingRowView: View {
    let row: WorkingRow

    var body: some View {
        HomeRow(
            title: row.card.cardTitle,
            color: Theme.folder(row.project.color),
            detail: [row.project.name, row.card.lastLine].compactMap { $0 }.joined(separator: " · "),
            time: row.since.map { since in { now in Waited.text(since: since, now: now) } }
        )
        .opacity(row.machine.away ? 0.5 : 1)
        .accessibilityIdentifier("working-\(row.card.sessionId)")
    }
}

/// The home's two kinds of row: a title over a line of detail, led by a
/// project's colour, with a time at the end that keeps up.
private struct HomeRow: View {
    let title: String
    let color: RGBA?
    let detail: String
    let time: ((Date) -> String)?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Circle()
                .fill(color ?? Theme.folder(.graphite))
                .frame(width: 10, height: 10)
                .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                Text(detail)
                    .font(.subheadline)
                    .foregroundStyle(Theme.text2)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            if let time {
                TimelineView(.periodic(from: .now, by: 30)) { context in
                    Text(time(context.date))
                        .font(.footnote.monospacedDigit())
                        .foregroundStyle(Theme.text3)
                }
            }
        }
        .padding(.vertical, 2)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

/// An empty What needs you (MOB-108): `Nothing needs you.` beside the
/// sparkle, still.
struct NothingNeedsYou: View {
    var body: some View {
        HStack(spacing: 10) {
            Sparkle(size: 16)
            Text("Nothing needs you.")
                .foregroundStyle(Theme.text2)
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("nothing-needs-you")
    }
}

/// `What needs you · 3` (MOB-113): the count, while the app is open.
enum HomeTitle {
    static func text(_ count: Int) -> String {
        count == 0 ? "What needs you" : "What needs you · \(count)"
    }
}
