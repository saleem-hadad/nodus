import SwiftUI

/// Claude's words as Markdown (27 MOB-120, CHAT-009): paragraphs, headings,
/// lists, quotes, code and tables, each a block of its own, with inline
/// code in the accent on a wash of it (CHAT-047). The words can be
/// selected.
struct MarkdownView: View {
    let markdown: String
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let blocks = Markdown.blocks(markdown, codeWash: scheme == .dark ? 0.16 : 0.09)
        VStack(alignment: .leading, spacing: 10) {
            ForEach(blocks) { block in
                BlockView(block: block)
            }
        }
        .textSelection(.enabled)
    }
}

/// One block of Claude's words.
private struct BlockView: View {
    let block: Markdown.Block

    var body: some View {
        switch block.kind {
        case .paragraph:
            Text(block.text)
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)
        case .heading(let level):
            Text(block.text)
                .font(level == 1 ? .title3.weight(.semibold) : level == 2 ? .headline : .subheadline.weight(.semibold))
                .foregroundStyle(Theme.text)
                .padding(.top, 4)
        case .item(let depth, let marker):
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(marker)
                    .foregroundStyle(Theme.text2)
                    .monospacedDigit()
                    .frame(minWidth: 14, alignment: .trailing)
                Text(block.text)
                    .foregroundStyle(Theme.text)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.leading, CGFloat(depth) * 18)
        case .quote:
            Text(block.text)
                .foregroundStyle(Theme.text2)
                .padding(.leading, 12)
                .overlay(alignment: .leading) {
                    RoundedRectangle(cornerRadius: 1.5).fill(Theme.borderStrong).frame(width: 3)
                }
        case .code:
            ScrollView(.horizontal, showsIndicators: false) {
                Text(block.text)
                    .font(.system(.footnote, design: .monospaced))
                    .foregroundStyle(Theme.text)
                    .padding(12)
            }
            .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Theme.separator))
        case .rule:
            Rectangle().fill(Theme.border).frame(height: 0.5).padding(.vertical, 4)
        case .table(let rows):
            ScrollView(.horizontal, showsIndicators: false) {
                Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 6) {
                    ForEach(rows.indices, id: \.self) { r in
                        GridRow {
                            ForEach(rows[r].cells.indices, id: \.self) { c in
                                Text(rows[r].cells[c])
                                    .font(.subheadline.weight(rows[r].header ? .semibold : .regular))
                                    .foregroundStyle(rows[r].header ? Theme.text : Theme.text)
                            }
                        }
                        if rows[r].header {
                            Rectangle().fill(Theme.border).frame(height: 0.5).gridCellUnsizedAxes(.horizontal)
                        }
                    }
                }
                .padding(.vertical, 2)
            }
        }
    }
}

/// Markdown read into blocks, by the structure `AttributedString` parses.
enum Markdown {
    struct Block: Identifiable, Hashable {
        let id: Int
        let kind: Kind
        let text: AttributedString
    }

    enum Kind: Hashable {
        case paragraph
        case heading(Int)
        /// A list item's paragraph, `depth` lists in, with its bullet or
        /// number; a later paragraph of the same item has none.
        case item(depth: Int, marker: String)
        case quote
        case code
        case rule
        case table([TableRow])
    }

    struct TableRow: Hashable {
        var header: Bool
        var cells: [AttributedString]
    }

    /// The blocks of `markdown`. Words that don't parse are one paragraph.
    static func blocks(_ markdown: String, codeWash: Double = 0.09) -> [Block] {
        guard
            var parsed = try? AttributedString(
                markdown: markdown,
                options: .init(allowsExtendedAttributes: true, interpretedSyntax: .full, failurePolicy: .returnPartiallyParsedIfPossible))
        else {
            return [Block(id: 0, kind: .paragraph, text: AttributedString(markdown))]
        }
        style(&parsed, codeWash: codeWash)
        var blocks: [Block] = []
        var tables: [Int: (at: Int, rows: [Int: TableRow])] = [:]
        var items = Set<Int>()
        var previous: Int?
        for (intent, range) in parsed.runs[\.presentationIntent] {
            let text = AttributedString(parsed[range])
            let components = intent?.components ?? []
            // A table's cells gather into its one block.
            if let table = components.first(where: { if case .table = $0.kind { true } else { false } }) {
                var rowIndex = 0
                var header = false
                var column = 0
                for component in components {
                    switch component.kind {
                    case .tableHeaderRow: header = true
                    case .tableRow(let index): rowIndex = index
                    case .tableCell(let index): column = index
                    default: break
                    }
                }
                let key = header ? -1 : rowIndex
                if tables[table.identity] == nil {
                    tables[table.identity] = (blocks.count, [:])
                    blocks.append(Block(id: blocks.count, kind: .table([]), text: ""))
                }
                var row = tables[table.identity]!.rows[key] ?? TableRow(header: header, cells: [])
                while row.cells.count <= column {
                    row.cells.append("")
                }
                row.cells[column] += text
                tables[table.identity]!.rows[key] = row
                previous = nil
                continue
            }
            // The runs of one block share its innermost part: a link or
            // code inside a paragraph splits the runs, not the block.
            let identity = components.first?.identity
            if let identity, identity == previous, let last = blocks.last {
                blocks[blocks.count - 1] = Block(id: last.id, kind: last.kind, text: last.text + text)
            } else {
                blocks.append(Block(id: blocks.count, kind: kind(of: components, items: &items), text: text))
            }
            previous = identity
        }
        for (_, table) in tables {
            let rows = table.rows.sorted { $0.key < $1.key }.map(\.value)
            blocks[table.at] = Block(id: blocks[table.at].id, kind: .table(rows), text: "")
        }
        // A code block's last line ends in a newline of its own.
        return blocks.map { block in
            guard block.kind == .code else { return block }
            var text = block.text
            while text.characters.last?.isNewline == true {
                text.characters.removeLast()
            }
            return Block(id: block.id, kind: .code, text: text)
        }
    }

    private static func kind(of components: [PresentationIntent.IntentType], items: inout Set<Int>) -> Kind {
        var depth = -1
        var marker: String?
        var ordered = false
        // Innermost first: the item before its list.
        for component in components {
            switch component.kind {
            case .listItem(let ordinal):
                if marker == nil {
                    let first = items.insert(component.identity).inserted
                    marker = first ? "\(ordinal)" : ""
                }
                depth += 1
            case .orderedList:
                if depth == 0 { ordered = true }
            default: break
            }
        }
        if let marker {
            let shown = marker.isEmpty ? "" : ordered ? "\(marker)." : "•"
            return .item(depth: max(0, depth), marker: shown)
        }
        for component in components {
            switch component.kind {
            case .header(let level): return .heading(level)
            case .codeBlock: return .code
            case .blockQuote: return .quote
            case .thematicBreak: return .rule
            default: continue
            }
        }
        return .paragraph
    }

    /// Inline code in the accent on a wash of it (CHAT-047), in mono.
    private static func style(_ text: inout AttributedString, codeWash: Double) {
        for (inline, range) in text.runs[\.inlinePresentationIntent] {
            guard let inline, inline.contains(.code) else { continue }
            text[range].font = .system(.callout, design: .monospaced)
            text[range].foregroundColor = Theme.accent.color
            text[range].backgroundColor = Theme.accent.color.opacity(codeWash)
        }
        for (link, range) in text.runs[\.link] where link != nil {
            text[range].foregroundColor = Theme.accent.color
        }
    }
}
