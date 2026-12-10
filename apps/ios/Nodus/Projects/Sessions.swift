import Foundation
import NodusKit

extension SessionCard {
    /// The board's title for it (`card_title`, UI-083): the user's, else
    /// the transcript's, else `New session`.
    var cardTitle: String {
        if let title, !title.isEmpty {
            return title
        }
        if let title = meta?.title, !title.isEmpty {
            return title
        }
        return kind == .terminal ? "Terminal" : "New session"
    }

    /// Claude's last words on one line, without Markdown's marks: the
    /// card's last line.
    var lastLine: String? {
        guard let text = meta?.lastAssistantText else { return nil }
        let plain = text.replacingOccurrences(of: "**", with: "").replacingOccurrences(of: "`", with: "")
        let line = plain.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return line.isEmpty ? nil : line
    }

    /// When it was last active: its transcript's last change, or when the
    /// card was made.
    var lastActive: Double {
        meta?.updatedAt ?? createdAt
    }

    /// A Claude card the board draws (MOB-116): not a terminal, not
    /// archived, and not one kept off the board: an action's run, a view's
    /// brain, a rail's session, the coordinator's, a doc's Claude or an
    /// answer bubble's.
    var onTheBoard: Bool {
        kind != .terminal && !archived && runOf.isNothing && viewOf.isNothing && rail.isNothing && inside != true
            && docOf.isNothing && answerBubble != true
    }

    /// A Claude session at work now (MOB-109), as the project's counts have
    /// it: a rail's or a run's too, but a view's brain is its view's, and a
    /// doc's Claude and an answer bubble's aren't counted.
    var workingNow: Bool {
        status == .working && live && kind != .terminal && !archived && viewOf.isNothing && docOf.isNothing
            && answerBubble != true
    }
}

/// How the Sessions tab lists a project's sessions (MOB-116): the board's
/// Claude cards, the most recently active first.
enum SessionOrder {
    static func listed(_ cards: [SessionCard]) -> [SessionCard] {
        cards.filter(\.onTheBoard).sorted { $0.lastActive > $1.lastActive }
    }
}

extension Optional where Wrapped == String {
    /// Nil or empty, as the domain writes "none" both ways.
    var isNothing: Bool {
        self?.isEmpty ?? true
    }
}
