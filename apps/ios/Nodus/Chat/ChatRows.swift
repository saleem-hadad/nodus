import Foundation
import NodusKit

/// A session's chat, on one of the machines.
struct ChatRef: Hashable {
    var machine: MachineModel.ID
    var project: Project.ID
    var session: String

    var projectRef: ProjectRef {
        ProjectRef(machine: machine, project: project)
    }
}

/// One row of a chat as it's drawn (27 MOB-120, CHAT-009): the user's
/// message, one of Claude's blocks, a run of tool calls on one card, a
/// notice or an error row.
struct ChatRow: Identifiable, Hashable {
    enum Body: Hashable {
        /// What the user said, with what its bubble shows.
        case user(ChatEntry.User, Shown?)
        case words(ChatEntry.Words)
        case tools([ChatEntry.Tool])
        /// A chart, stats or a table, with what it shows read (MOB-141).
        case visual(ChatEntry.Visual, Show?)
        /// A form, with its questions read (MOB-140).
        case questions(ChatEntry.Questions, Show?)
        case page(ChatEntry.Page)
        case consult(ChatEntry.Consult)
        case notice(ChatEntry.Notice)
        case apiError(ChatEntry.APIError)
        case other(ChatEntry.Other)
    }

    /// Its first entry's id.
    let id: String
    let body: Body
    /// Claude's first row after the user spoke: it carries Claude's mark,
    /// name and time (CHAT-035).
    let header: Bool
    /// When its first entry was written, in ms since the epoch.
    let at: Double

    var isUser: Bool {
        if case .user = body { true } else { false }
    }

    /// CHAT-009: consecutive tool calls make one row, and Claude's first
    /// row after the user's carries its name, as the Mac's `rows_of` has
    /// them. A notice or an error row is no one's. Rows the chat doesn't
    /// draw (a newer machine's kind) are left out.
    static func make(_ entries: [ChatEntry], shown: [String: Shown] = [:], shows: [String: Show] = [:])
        -> [ChatRow]
    {
        var rows: [ChatRow] = []
        var claudeSpoke = false
        var i = 0
        while i < entries.count {
            let entry = entries[i]
            i += 1
            func claude(_ body: Body) {
                rows.append(ChatRow(id: entry.id, body: body, header: !claudeSpoke, at: entry.at))
                claudeSpoke = true
            }
            switch entry {
            case .user(let user):
                rows.append(ChatRow(id: user.id, body: .user(user, shown[user.id]), header: false, at: user.at))
                claudeSpoke = false
            case .notice(let notice):
                rows.append(ChatRow(id: notice.id, body: .notice(notice), header: false, at: notice.at))
            case .apiError(let error):
                rows.append(ChatRow(id: error.id, body: .apiError(error), header: false, at: error.at))
            case .tool(let first):
                var run = [first]
                while i < entries.count, case .tool(let next) = entries[i] {
                    run.append(next)
                    i += 1
                }
                claude(.tools(run))
            case .words(let words): claude(.words(words))
            case .visual(let visual): claude(.visual(visual, shows[visual.id]))
            case .questions(let questions): claude(.questions(questions, shows[questions.id]))
            case .page(let page): claude(.page(page))
            case .consult(let consult): claude(.consult(consult))
            case .other: break
            }
        }
        return rows
    }
}

/// The chat's words, as the Mac's chat has them.
enum ChatWords {
    /// `Queued while Claude worked` or `Sent while Claude worked` over a
    /// message that went in while Claude worked (CHAT-037).
    static func how(_ user: ChatEntry.User) -> String? {
        if user.queued {
            "Queued while Claude worked"
        } else if user.midTurn {
            "Sent while Claude worked"
        } else {
            nil
        }
    }

    /// An error row's words, Claude Code's `API Error: ` taken off the
    /// front (CHAT-053).
    static func error(_ text: String) -> String {
        text.hasPrefix("API Error: ") ? String(text.dropFirst("API Error: ".count)) : text
    }

    /// A form's or page's answers as `question: answer` lines (CHAT-007),
    /// in the order they were sent: the order their questions come in the
    /// message that carried them.
    static func answers(_ answers: Answers, in message: String) -> [(question: String, answer: String)] {
        guard case .object(let fields) = answers.answers else {
            let text = answers.answers.text
            return text.isEmpty ? [] : [("", text)]
        }
        let place = { (key: String) in
            message.range(of: "\"\(key)\"").map { message.distance(from: message.startIndex, to: $0.lowerBound) }
                ?? Int.max
        }
        return fields.keys
            .sorted { (place($0), $0) < (place($1), $1) }
            .map { ($0, fields[$0]!.text) }
    }

    /// What Claude is doing while it works (CHAT-019): `Thinking…` while
    /// the last row is still the user's, what the tool it's running does,
    /// or `Working…`.
    static func doing(_ rows: [ChatRow]) -> String {
        switch rows.last?.body {
        case .user: "Thinking…"
        case .tools(let run) where run.last?.done == false:
            doing(name: run.last!.name, detail: run.last!.detail)
        default: "Working…"
        }
    }

    /// What a running tool does, in a few words (`look::doing` on the Mac):
    /// `Reading look.rs`, `Running cargo test`, `Searching for “round”`.
    static func doing(name: String, detail: String) -> String {
        let line = detail.split(separator: "\n", omittingEmptySubsequences: false).first.map(String.init) ?? ""
        let what = clip(line.trimmingCharacters(in: .whitespaces), 40)
        let verb = { (verb: String, alone: String) in what.isEmpty ? alone : "\(verb) \(what)" }
        let quoted = { (verb: String, alone: String) in what.isEmpty ? alone : "\(verb) “\(what)”" }
        switch name {
        case "Read", "NotebookRead": return verb("Reading", "Reading a file")
        case "Edit", "MultiEdit", "NotebookEdit": return verb("Editing", "Editing a file")
        case "Write": return verb("Writing", "Writing a file")
        case "Bash", "BashOutput": return verb("Running", "Running a command")
        case "Grep": return quoted("Searching for", "Searching")
        case "Glob", "LS": return verb("Finding", "Finding files")
        case "WebFetch":
            let host = line.components(separatedBy: "://").dropFirst().first?.split(separator: "/").first
                .map(String.init) ?? ""
            return host.isEmpty ? "Reading a page" : "Reading \(clip(host, 40))"
        case "WebSearch": return quoted("Searching the web for", "Searching the web")
        case "Task", "Agent": return verb("Agent:", "Running an agent")
        case "TodoWrite": return "Planning"
        case "ToolSearch": return "Finding tools"
        case "Skill": return verb("Using", "Using a skill")
        default: return "Using \(name.replacingOccurrences(of: "_", with: " "))"
        }
    }

    /// `text` cut to `max` characters, an ellipsis ending what was cut.
    static func clip(_ text: String, _ max: Int) -> String {
        guard text.count > max else { return text }
        return text.prefix(max - 1).trimmingCharacters(in: .whitespaces) + "…"
    }

    /// When Claude spoke, beside its name (`format_time` on the Mac): the
    /// time today, else the day and the time.
    static func time(_ ms: Double, now: Date = .now, calendar: Calendar = .current, locale: Locale = .current)
        -> String
    {
        let date = Date(timeIntervalSince1970: ms / 1000)
        var clock = Date.FormatStyle(date: .omitted, time: .shortened, locale: locale, calendar: calendar)
        clock.timeZone = calendar.timeZone
        let time = date.formatted(clock)
        if calendar.isDate(date, inSameDayAs: now) {
            return time
        }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now),
            calendar.isDate(date, inSameDayAs: yesterday)
        {
            return "Yesterday, \(time)"
        }
        var day = Date.FormatStyle(locale: locale, calendar: calendar).day().month(.abbreviated)
        day.timeZone = calendar.timeZone
        return "\(date.formatted(day)), \(time)"
    }

    /// How long a turn has run: `12s`, `4m 12s`, `1h 4m`.
    static func took(_ seconds: TimeInterval) -> String {
        let seconds = max(0, Int(seconds))
        if seconds < 60 {
            return "\(seconds)s"
        }
        if seconds < 3600 {
            return "\(seconds / 60)m \(seconds % 60)s"
        }
        return "\(seconds / 3600)h \(seconds % 3600 / 60)m"
    }

    /// A page card's state (CHAT-028).
    static func page(_ page: ChatEntry.Page) -> String {
        if page.viewId == nil {
            "Putting it on the board…"
        } else if page.answered != nil {
            "On the board · Answered"
        } else {
            "On the board, beside this session"
        }
    }

    /// How a consultation is getting on (CONS-036), from its last round.
    static func consult(_ consult: Consultation) -> String {
        guard let round = consult.rounds.last else { return "Asked" }
        if let failed = round.failed {
            return failed
        }
        if round.answer != nil {
            return "Answered"
        }
        return round.stopped ? "Stopped without answering" : "Thinking it over…"
    }
}
