import Foundation

/// What a visual or a form in a chat shows (27 MOB-140, MOB-141), read by
/// the Rust core with `nodus-visual`, as the Mac's chat reads it: a chart
/// as its data, ready for Swift Charts, and a form as its questions.
public enum Show: Codable, Hashable, Sendable {
    case visual(VisualShow)
    case form(FormShow)
    /// Its spec can't be read: what can't be shown, and why, in the Mac's
    /// words.
    case cant(what: String, why: String)

    private enum Keys: String, CodingKey {
        case visual, form, cant
    }

    private struct Cant: Codable {
        var what: String
        var why: String
    }

    public init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: Keys.self)
        if let visual = try fields.decodeIfPresent(VisualShow.self, forKey: .visual) {
            self = .visual(visual)
        } else if let form = try fields.decodeIfPresent(FormShow.self, forKey: .form) {
            self = .form(form)
        } else {
            let cant = try fields.decodeIfPresent(Cant.self, forKey: .cant)
                ?? Cant(what: "This can’t be shown", why: "It’s from a newer version of Nodus.")
            self = .cant(what: cant.what, why: cant.why)
        }
    }

    public func encode(to encoder: any Encoder) throws {
        var fields = encoder.container(keyedBy: Keys.self)
        switch self {
        case .visual(let visual): try fields.encode(visual, forKey: .visual)
        case .form(let form): try fields.encode(form, forKey: .form)
        case .cant(let what, let why): try fields.encode(Cant(what: what, why: why), forKey: .cant)
        }
    }
}

// MARK: - Visuals

/// A visual: its title, then its parts top to bottom (`show_visual`).
public struct VisualShow: Codable, Hashable, Sendable {
    public var title: String?
    public var rows: [VisualPart]
}

/// One part of a visual: a chart, stat tiles, a table, Markdown, or parts
/// side by side.
public struct VisualPart: Codable, Hashable, Sendable {
    public var title: String?
    public var body: Body

    public indirect enum Body: Hashable, Sendable {
        case chart(ChartPlot)
        case stats([StatTile])
        case table(TableShow)
        case text(String)
        case columns([VisualPart])
        /// A part from a newer version.
        case other
    }

    private enum Keys: String, CodingKey {
        case kind, title, chart, stats, table, text, columns
    }

    public init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: Keys.self)
        title = try fields.decodeIfPresent(String.self, forKey: .title)
        switch try fields.decode(String.self, forKey: .kind) {
        case "chart": body = .chart(try fields.decode(ChartPlot.self, forKey: .chart))
        case "stats": body = .stats(try fields.decode([StatTile].self, forKey: .stats))
        case "table": body = .table(try fields.decode(TableShow.self, forKey: .table))
        case "text": body = .text(try fields.decode(String.self, forKey: .text))
        case "columns": body = .columns(try fields.decode([VisualPart].self, forKey: .columns))
        default: body = .other
        }
    }

    public func encode(to encoder: any Encoder) throws {
        var fields = encoder.container(keyedBy: Keys.self)
        try fields.encodeIfPresent(title, forKey: .title)
        switch body {
        case .chart(let plot):
            try fields.encode("chart", forKey: .kind)
            try fields.encode(plot, forKey: .chart)
        case .stats(let stats):
            try fields.encode("stats", forKey: .kind)
            try fields.encode(stats, forKey: .stats)
        case .table(let table):
            try fields.encode("table", forKey: .kind)
            try fields.encode(table, forKey: .table)
        case .text(let text):
            try fields.encode("text", forKey: .kind)
            try fields.encode(text, forKey: .text)
        case .columns(let parts):
            try fields.encode("columns", forKey: .kind)
            try fields.encode(parts, forKey: .columns)
        case .other:
            try fields.encode("other", forKey: .kind)
        }
    }
}

/// A stat tile: a big value, what it is, and a note in its tone.
public struct StatTile: Codable, Hashable, Sendable {
    public var label: String
    public var value: String
    public var note: String?
    /// `neutral`, `good` or `bad`.
    public var tone: String
}

/// A table: its header (empty when it has none), rows as wide as the
/// widest, and which columns hold numbers.
public struct TableShow: Codable, Hashable, Sendable {
    public var columns: [String]
    public var rows: [[String]]
    public var numeric: [Bool]
}

/// A chart's data, grouped, aggregated, ordered and stacked as the Mac's
/// chart has it (`nodus_visual::Plot`), with the axes, ticks and legend
/// left to Swift Charts.
public struct ChartPlot: Codable, Hashable, Sendable {
    /// `bar`, `line`, `area`, `point`, `circle`, `square` or `arc`.
    public var mark: String
    /// Bars that run across: y is the categories, x the measure.
    public var horizontal: Bool
    /// The plot's own height, without its axes and legend.
    public var height: Double
    /// Dots on a line's points.
    public var point: Bool
    public var innerRadius: Double?
    public var title: String?
    /// The axes as drawn, across and down; a pie has none.
    public var x: PlotAxis?
    public var y: PlotAxis?
    /// What the colours stand for, in the palette's order.
    public var keys: [String]
    public var legend: Bool
    /// Grouped bars' groups, side by side in each category.
    public var groups: [String]
    public var marks: [PlotMark]
}

public struct PlotAxis: Codable, Hashable, Sendable {
    /// `band`, `linear` or `time`.
    public var scale: String
    /// A band's categories, in order.
    public var categories: [String]?
    /// Its span, when the spec or a share fixes it; a time's in ms.
    public var from: Double?
    public var to: Double?
    /// The span has zero in it.
    public var zero: Bool
    /// Its ticks read as percentages: a normalized stack.
    public var percent: Bool
    public var title: String?
    public var shown: Bool
}

/// Where a mark sits along an axis: a category, or a number (a time in ms).
public enum PlotPos: Codable, Hashable, Sendable {
    case category(String)
    case value(Double)

    public init(from decoder: any Decoder) throws {
        let value = try decoder.singleValueContainer()
        if let name = try? value.decode(String.self) {
            self = .category(name)
        } else {
            self = .value(try value.decode(Double.self))
        }
    }

    public func encode(to encoder: any Encoder) throws {
        var value = encoder.singleValueContainer()
        switch self {
        case .category(let name): try value.encode(name)
        case .value(let number): try value.encode(number)
        }
    }

    public var category: String {
        switch self {
        case .category(let name): name
        case .value(let number): String(number)
        }
    }

    public var number: Double {
        switch self {
        case .category: 0
        case .value(let number): number
        }
    }
}

/// One bar, segment, point of a line or area, dot or slice.
public struct PlotMark: Codable, Hashable, Sendable {
    /// Along the category or time axis; a dot's x; a slice's name.
    public var at: PlotPos
    /// A dot's y.
    public var y: PlotPos?
    /// Where a bar or area runs along the measure axis; a line's point is
    /// at `hi`.
    public var lo: Double
    public var hi: Double
    public var value: Double
    /// Its colour: its place in the plot's keys.
    public var key: Int
    public var group: Int?
}

// MARK: - Forms

/// A form of questions (`ask`), as the Mac's asks it (FORM-002…FORM-011).
public struct FormShow: Codable, Hashable, Sendable {
    public var title: String
    /// The Send button's words.
    public var submit: String
    /// It has the form's own notes box: two questions or more.
    public var notes: Bool
    public var questions: [FormQuestion]
    /// What was sent, once the transcript shows it was (CHAT-007).
    public var answered: FormState?
}

public struct FormQuestion: Codable, Hashable, Sendable {
    public var tag: String?
    public var title: String
    public var detail: String?
    /// Several choices may be picked.
    public var multiple: Bool
    /// Answered in words, not by choosing.
    public var text: Bool
    public var placeholder: String
    /// Its own, then `Other / none of these`; none for words.
    public var choices: [FormChoice]
}

public struct FormChoice: Codable, Hashable, Sendable {
    /// a, b, c…
    public var letter: String
    public var label: String
    public var detail: String?
    public var recommended: Bool
}

/// What's picked and written in a form, question by question: a choice
/// by its place among the question's choices.
public struct FormState: Codable, Hashable, Sendable {
    public var picks: [[Int]]
    public var texts: [String]
    public var notes: [String]
    public var extra: String

    /// Nothing picked or written.
    public init(_ form: FormShow) {
        let n = form.questions.count
        picks = Array(repeating: [], count: n)
        texts = Array(repeating: "", count: n)
        notes = Array(repeating: "", count: n)
        extra = ""
    }

    /// Picks a choice, or clears it when it's picked already. A question
    /// with one answer drops its other pick.
    public mutating func toggle(_ question: Int, _ choice: Int, multiple: Bool) {
        guard picks.indices.contains(question) else { return }
        if let at = picks[question].firstIndex(of: choice) {
            picks[question].remove(at: at)
        } else if multiple {
            picks[question].append(choice)
            picks[question].sort()
        } else {
            picks[question] = [choice]
        }
    }

    public func picked(_ question: Int, _ choice: Int) -> Bool {
        picks.indices.contains(question) && picks[question].contains(choice)
    }
}

/// A form's answers as they go to Claude (CHAT-027).
public enum FormAnswers {
    /// The `<nodus-answers>` envelope `to` the form's entry, titled as the
    /// form is, with what `state` picked and wrote, made by the Rust core
    /// as the Mac makes it.
    public static func message(to id: String, spec: JSONValue, state: FormState) throws -> String {
        try formMessage(to: id, spec: Wire.encode(spec), state: Wire.encode(state))
    }
}

// MARK: - Pages

extension MachineConnection {
    /// A view's page, an upload or a board picture, as the machine serves
    /// it (`GET /api/files/<id>`, MOB-194). A 404 comes back as a file; it
    /// throws only when no answer came.
    public func download(_ id: String) async throws -> PageFile {
        try await machine.download(id: id)
    }
}
