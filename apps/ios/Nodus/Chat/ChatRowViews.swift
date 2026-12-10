import NodusKit
import SwiftUI

/// One row of the chat (27 MOB-120): the user's on the right, Claude's on
/// the left under its name when it's the first since the user spoke,
/// notices in the middle.
struct ChatRowView: View {
    let row: ChatRow
    /// `Continue` on an error row that offers it (CHAT-053).
    var carryOn: (() -> Void)?
    /// What a form sends with, and keeps its answers in (MOB-140); a chat
    /// that can't send has none, and its forms only show.
    var reply: ReplyModel?
    /// Opens a page full screen (MOB-142); none while its machine is away.
    var openPage: ((ChatEntry.Page) -> Void)?

    var body: some View {
        switch row.body {
        case .user(let user, let shown):
            UserRow(user: user, shown: shown)
                .accessibilityIdentifier(user.answers == nil ? "chat-user-\(row.id)" : "chat-answers-\(row.id)")
        case .notice(let notice):
            NoticeRow(text: notice.text)
                .accessibilityIdentifier("chat-notice-\(row.id)")
        case .apiError(let error):
            ErrorRow(error: error, carryOn: carryOn)
        default:
            VStack(alignment: .leading, spacing: 8) {
                if row.header {
                    ClaudeHeader(at: row.at)
                }
                claude
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    @ViewBuilder private var claude: some View {
        switch row.body {
        case .words(let words):
            MarkdownView(markdown: words.markdown)
                .accessibilityIdentifier("chat-words-\(row.id)")
        case .tools(let run):
            ToolCard(run: run)
                .accessibilityIdentifier("chat-tools-\(row.id)")
        case .visual(let visual, let show):
            switch show {
            case .visual(let read):
                VisualCard(visual: read)
            case .cant(let what, let why):
                CantShow(what: what, why: why)
            default:
                // From a snapshot kept before visuals were read.
                ShowCard(
                    systemImage: "chart.bar", title: visual.spec["title"]?.string ?? "A chart",
                    state: "Shows once its machine is back")
            }
        case .questions(let questions, let show):
            switch show {
            case .form(let form):
                FormRow(questions: questions, form: form, reply: reply)
            case .cant(let what, let why):
                CantShow(what: what, why: why)
                    .accessibilityIdentifier("chat-form-\(row.id)")
            default:
                ShowCard(
                    systemImage: "checklist", title: questions.spec["title"]?.string ?? "Questions for you",
                    state: questions.answered == nil ? "Waiting for your answers" : "Answered",
                    answered: questions.answered != nil
                )
                .accessibilityIdentifier("chat-form-\(row.id)")
            }
        case .page(let page):
            let card = ShowCard(
                systemImage: "macwindow", title: page.title, state: ChatWords.page(page),
                answered: page.answered != nil, opens: openPage != nil && page.viewId != nil)
            if let openPage, page.viewId != nil {
                Button {
                    openPage(page)
                } label: {
                    card
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("chat-page-\(row.id)")
            } else {
                card
            }
        case .consult(let consult):
            ShowCard(
                systemImage: "person.2", title: "Asked \(consult.consult.consultant)",
                state: ChatWords.consult(consult.consult),
                detail: consult.consult.rounds.last?.ask)
        default:
            EmptyView()
        }
    }
}

/// Claude's mark, `Claude` and the time, at the head of a reply (CHAT-035).
struct ClaudeHeader: View {
    let at: Double

    var body: some View {
        HStack(spacing: 8) {
            ClaudeAvatar(size: 22)
            Text("Claude")
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(Theme.text)
            if at > 0 {
                Text(ChatWords.time(at))
                    .font(.footnote)
                    .foregroundStyle(Theme.text3)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// The sparkle in the secondary text colour, on a round tile of the sunken
/// surface with a hairline (CHAT-035).
struct ClaudeAvatar: View {
    let size: CGFloat

    var body: some View {
        Image(systemName: "sparkle")
            .font(.system(size: size * 0.5, weight: .medium))
            .foregroundStyle(Theme.text2)
            .frame(width: size, height: size)
            .background(Theme.sunken, in: Circle())
            .overlay(Circle().strokeBorder(Theme.border, lineWidth: 0.5))
    }
}

/// The accent's light wash under the user's words (CHAT-037): 11% on the
/// light theme, 20% on the dark.
struct BubbleWash: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> Color.Resolved {
        var colour = Theme.accent.resolve(in: environment)
        colour.opacity = environment.colorScheme == .dark ? 0.2 : 0.11
        return colour
    }
}

/// The bubble's shape: corners of 18, but 6 at the bottom right.
private let bubble = UnevenRoundedRectangle(
    topLeadingRadius: 18, bottomLeadingRadius: 18, bottomTrailingRadius: 6, topTrailingRadius: 18)

/// What the user said (CHAT-005, CHAT-037): a bubble on the right, at most
/// 82% of the column wide, with `Queued while Claude worked` over it when
/// it was queued, and what it carried over its words. The answers to a form
/// are the same bubble, its title after a tick (CHAT-007). What the board
/// told a coordinator is quiet rows (COORD-052).
private struct UserRow: View {
    let user: ChatEntry.User
    let shown: Shown?

    var body: some View {
        if let board = shown?.board, !board.isEmpty {
            BoardRows(lines: board)
        } else {
            VStack(alignment: .trailing, spacing: 4) {
                if let how = ChatWords.how(user) {
                    Text(how)
                        .font(.caption)
                        .foregroundStyle(Theme.text3)
                }
                if let carried = shown?.carried, !carried.isEmpty {
                    CarriedChips(carried: carried)
                }
                if let answers = user.answers {
                    AnswersCard(answers: answers, message: user.text)
                } else if !words.isEmpty {
                    Text(words)
                        .foregroundStyle(Theme.text)
                        .textSelection(.enabled)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 9)
                        .background(BubbleWash(), in: bubble)
                }
            }
            .containerRelativeFrame(.horizontal, alignment: .trailing) { width, _ in width * 0.82 }
            .frame(maxWidth: .infinity, alignment: .trailing)
        }
    }

    private var words: String {
        shown?.words ?? user.text
    }
}

/// The answers a form or a page sent (CHAT-007): a tick and its title, then
/// each answer as `question: answer`.
private struct AnswersCard: View {
    let answers: Answers
    let message: String

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Label {
                Text(answers.title)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Theme.text)
            } icon: {
                Image(systemName: "checkmark.circle.fill")
                    .foregroundStyle(Theme.added)
            }
            ForEach(Array(ChatWords.answers(answers, in: message).enumerated()), id: \.offset) { _, line in
                (Text(line.question.isEmpty ? "" : "\(line.question): ").foregroundStyle(Theme.text2)
                    + Text(line.answer).foregroundStyle(Theme.text))
                    .font(.subheadline)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(BubbleWash(), in: bubble)
        .accessibilityElement(children: .combine)
    }
}

/// What a message carried, each by name (CHAT-069), over its bubble.
private struct CarriedChips: View {
    let carried: [Shown.Carried]

    var body: some View {
        HStack(spacing: 6) {
            ForEach(Array(carried.enumerated()), id: \.offset) { _, thing in
                Label(thing.name, systemImage: icon(thing.kind))
                    .font(.caption)
                    .lineLimit(1)
                    .foregroundStyle(Theme.text2)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .background(Theme.sunken, in: Capsule())
                    .overlay(Capsule().strokeBorder(Theme.border, lineWidth: 0.5))
            }
        }
    }

    private func icon(_ kind: String) -> String {
        switch kind {
        case "picture": "photo"
        case "tab": "globe"
        case "text": "text.quote"
        default: "doc"
        }
    }
}

/// What the board told a coordinator, or a coordinator a member: a title
/// over words for each, quietly, on the left (COORD-052).
private struct BoardRows: View {
    let lines: [Shown.BoardLine]

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                VStack(alignment: .leading, spacing: 1) {
                    Text(line.title)
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(Theme.text)
                    Text(line.text)
                        .font(.footnote)
                        .foregroundStyle(Theme.text2)
                }
            }
        }
        .padding(.leading, 10)
        .overlay(alignment: .leading) {
            Rectangle().fill(Theme.border).frame(width: 2)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A notice (CHAT-039): a rounded pill in the middle, as wide as its words,
/// wrapping before the column's sides, with a hairline behind it reaching
/// to them, cut 10 points either side of the pill.
private struct NoticeRow: View {
    let text: String

    var body: some View {
        HStack(spacing: 10) {
            line
            Text(text)
                .font(.footnote)
                .foregroundStyle(Theme.text2)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 12)
                .padding(.vertical, 5)
                .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
                .layoutPriority(1)
            line
        }
        .accessibilityElement(children: .combine)
    }

    private var line: some View {
        Rectangle().fill(Theme.separator).frame(height: 0.5).frame(minWidth: 24)
    }
}

/// The API error Claude's turn ended on (CHAT-016, CHAT-053): the sunken
/// surface, a hairline and corners of 12; a red alert glyph, then its words
/// in the secondary colour, `API Error: ` taken off the front. Continue
/// comes with replying (S12).
private struct ErrorRow: View {
    let error: ChatEntry.APIError
    let carryOn: (() -> Void)?

    var body: some View {
        HStack(alignment: .center, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.footnote)
                    .foregroundStyle(Theme.waiting)
                Text(ChatWords.error(error.text))
                    .font(.subheadline)
                    .foregroundStyle(Theme.text2)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("chat-error-\(error.id)")
            if let carryOn {
                // CHAT-053, MOB-131: a round-ended button at its end.
                Button(action: carryOn) {
                    Text("Continue")
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(Theme.text)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 6)
                        .background(Theme.elevated, in: Capsule())
                        .overlay(Capsule().strokeBorder(Theme.border, lineWidth: 0.5))
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .fixedSize()
                .transition(.opacity)
                .accessibilityIdentifier("chat-error-continue")
            }
        }
        .padding(12)
        .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Theme.border, lineWidth: 0.5))
        .animation(.easeOut(duration: 0.18), value: carryOn == nil)
    }
}

/// A run of tool calls on one card (CHAT-038): the sunken surface, a
/// hairline, corners of 12. Each line has the tool's glyph in its tone,
/// its name and what it acted on in mono, the lines it changed, and how it
/// went: a tick, a cross, or the dots while it runs (CHAT-008). The last 3
/// show, with `Show N earlier calls` above them (CHAT-009).
private struct ToolCard: View {
    let run: [ChatEntry.Tool]
    @State private var all = false

    private static let shownAtFirst = 3

    var body: some View {
        let hidden = all ? 0 : max(0, run.count - Self.shownAtFirst)
        VStack(alignment: .leading, spacing: 0) {
            if run.count > Self.shownAtFirst {
                Button {
                    all.toggle()
                } label: {
                    Text(hidden > 0 ? "Show \(hidden) earlier \(hidden == 1 ? "call" : "calls")" : "Show fewer")
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(Theme.text2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("chat-tools-more")
                Rectangle().fill(Theme.separator).frame(height: 0.5)
            }
            ForEach(run.suffix(run.count - hidden), id: \.id) { tool in
                ToolLine(tool: tool)
            }
        }
        .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Theme.border, lineWidth: 0.5))
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }
}

private struct ToolLine: View {
    let tool: ChatEntry.Tool

    var body: some View {
        HStack(spacing: 8) {
            Group {
                if tool.done {
                    Image(systemName: ToolLook.glyph(tool.name))
                        .foregroundStyle(ToolLook.tone(tool.name))
                } else {
                    Dots(size: 12)
                }
            }
            .font(.system(size: 12, weight: .medium))
            .frame(width: 16)
            Text(tool.name)
                .font(.system(.footnote, design: .monospaced).weight(.medium))
                .foregroundStyle(Theme.text)
                .layoutPriority(1)
            Text(tool.detail)
                .font(.system(.footnote, design: .monospaced))
                .foregroundStyle(Theme.text2)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 4)
            if let changes = tool.changes {
                HStack(spacing: 4) {
                    Text("+\(changes.added)").foregroundStyle(Theme.added)
                    Text("−\(changes.removed)").foregroundStyle(Theme.removed)
                }
                .font(.system(.caption, design: .monospaced))
            }
            if tool.done {
                Image(systemName: tool.failed ? "xmark" : "checkmark")
                    .font(.system(size: 11, weight: .bold))
                    .foregroundStyle(tool.failed ? Theme.removed : Theme.added)
                    .transition(.opacity)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        // A call still running sits on the hover surface (CHAT-038).
        .background(tool.done ? AnyShapeStyle(.clear) : AnyShapeStyle(Theme.hover))
        .animation(.easeOut(duration: 0.2), value: tool.done)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(label)
    }

    private var label: String {
        let outcome = !tool.done ? "running" : tool.failed ? "failed" : "done"
        return [tool.name, tool.detail, outcome].filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

/// A tool's glyph and its tone (CHAT-038, CHAT-047): the accent for
/// reading, purple for searching, orange for editing, green for running,
/// and the tertiary colour for anything else.
enum ToolLook {
    static func glyph(_ name: String) -> String {
        switch name {
        case "Bash", "BashOutput", "KillShell", "KillBash": "terminal"
        case "Read", "NotebookRead": "eye"
        case "Edit", "MultiEdit", "Write", "NotebookEdit": "pencil"
        case "Grep", "Glob", "LS", "ToolSearch": "magnifyingglass"
        case "WebFetch", "WebSearch": "globe"
        case "Task", "Agent": "person.2"
        case "TodoWrite": "checklist"
        default: "sparkles"
        }
    }

    static func tone(_ name: String) -> ThemeColor {
        switch name {
        case "Read", "NotebookRead", "WebFetch", "WebSearch": Theme.accent
        case "Grep", "Glob", "LS", "ToolSearch": Theme.purple
        case "Edit", "MultiEdit", "Write", "NotebookEdit": Theme.working
        case "Bash", "BashOutput", "KillShell", "KillBash": Theme.added
        default: Theme.text3
        }
    }
}

/// What can't be shown, and why, in the Mac's words: `This chart can’t be
/// shown` over the spec's error, quietly.
struct CantShow: View {
    let what: String
    let why: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(what)
                .foregroundStyle(Theme.text2)
            Text(why)
                .foregroundStyle(Theme.text3)
        }
        .font(.footnote)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10)
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Theme.border, lineWidth: 0.5))
        .accessibilityElement(children: .combine)
    }
}

/// A chart, form, page or consultation in the chat, as a card: its glyph,
/// title and how it stands, with the small shadow (CHAT-038). Forms,
/// charts and pages open in a later slice (S13).
private struct ShowCard: View {
    let systemImage: String
    let title: String
    let state: String
    var answered = false
    var detail: String?
    /// A tap opens it: a chevron at its end.
    var opens = false

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: systemImage)
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(Theme.text2)
                .frame(width: 34, height: 34)
                .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 9))
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Theme.text)
                    .lineLimit(2)
                if let detail, !detail.isEmpty {
                    Text(detail)
                        .font(.footnote)
                        .foregroundStyle(Theme.text2)
                        .lineLimit(2)
                }
                HStack(spacing: 4) {
                    if answered {
                        Image(systemName: "checkmark")
                            .font(.system(size: 10, weight: .bold))
                            .foregroundStyle(Theme.added)
                    }
                    Text(state)
                        .font(.footnote)
                        .foregroundStyle(Theme.text3)
                }
            }
            Spacer(minLength: 0)
            if opens {
                Image(systemName: "chevron.right")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(Theme.text3)
            }
        }
        .padding(12)
        .background(Theme.elevated, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Theme.border, lineWidth: 0.5))
        .shadow(color: .black.opacity(0.06), radius: 3, y: 1)
        .accessibilityElement(children: .combine)
    }
}
