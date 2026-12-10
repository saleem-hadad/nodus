import Charts
import NodusKit
import SwiftUI

/// A visual in the chat (27 MOB-141, CHAT-010): stat tiles, tables,
/// Markdown and charts, top to bottom in a card, and side by side where
/// the visual says `columns` and there's room. On the raised surface with
/// a hairline, corners of 14 and the small shadow (CHAT-038). Charts are
/// Swift Charts, drawn from the data the Rust core grouped and stacked as
/// the Mac's chart does.
struct VisualCard: View {
    let visual: VisualShow

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let title = visual.title {
                Text(title)
                    .font(.headline)
                    .foregroundStyle(Theme.text)
                    .accessibilityIdentifier("visual-title")
            }
            ForEach(Array(visual.rows.enumerated()), id: \.offset) { _, part in
                PartView(part: part)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .background(Theme.elevated, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(Theme.border, lineWidth: 0.5))
        .shadow(color: .black.opacity(0.06), radius: 3, y: 1)
    }
}

/// One part, under its title.
private struct PartView: View {
    let part: VisualPart

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let title = part.title {
                Text(title)
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(Theme.text2)
            }
            switch part.body {
            case .chart(let plot):
                PlotView(plot: plot)
            case .stats(let stats):
                StatTiles(stats: stats)
            case .table(let table):
                TableView(table: table)
            case .text(let markdown):
                MarkdownView(markdown: markdown)
            case .columns(let parts):
                SideBySide {
                    ForEach(Array(parts.enumerated()), id: \.offset) { _, part in
                        PartView(part: part)
                    }
                }
            case .other:
                EmptyView()
            }
        }
    }
}

/// Parts side by side while each has 220 points, else one under another,
/// as the Mac's columns wrap.
private struct SideBySide: Layout {
    var spacing: CGFloat = 16
    var narrowest: CGFloat = 220

    private func across(_ width: CGFloat?, _ count: Int) -> Bool {
        guard let width, count > 1 else { return false }
        return (width - spacing * CGFloat(count - 1)) / CGFloat(count) >= narrowest
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 0
        if across(proposal.width, subviews.count) {
            let each = (width - spacing * CGFloat(subviews.count - 1)) / CGFloat(subviews.count)
            let height = subviews.map { $0.sizeThatFits(ProposedViewSize(width: each, height: nil)).height }.max() ?? 0
            return CGSize(width: width, height: height)
        }
        let heights = subviews.map { $0.sizeThatFits(ProposedViewSize(width: width, height: nil)).height }
        return CGSize(width: width, height: heights.reduce(0, +) + spacing * CGFloat(max(0, heights.count - 1)))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        if across(bounds.width, subviews.count) {
            let each = (bounds.width - spacing * CGFloat(subviews.count - 1)) / CGFloat(subviews.count)
            for (i, subview) in subviews.enumerated() {
                let x = bounds.minX + CGFloat(i) * (each + spacing)
                subview.place(at: CGPoint(x: x, y: bounds.minY), proposal: ProposedViewSize(width: each, height: nil))
            }
            return
        }
        var y = bounds.minY
        for subview in subviews {
            let size = subview.sizeThatFits(ProposedViewSize(width: bounds.width, height: nil))
            subview.place(at: CGPoint(x: bounds.minX, y: y), proposal: ProposedViewSize(width: bounds.width, height: nil))
            y += size.height + spacing
        }
    }
}

/// Stat tiles in rows that wrap, each at least 116 points: what it is, the
/// value large, and its note in its tone's colour; a tone with no note
/// shows as a dot.
private struct StatTiles: View {
    let stats: [StatTile]

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 116), spacing: 8)], alignment: .leading, spacing: 8) {
            ForEach(Array(stats.enumerated()), id: \.offset) { _, stat in
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        if stat.note == nil, let tone = tone(stat) {
                            Circle().fill(tone).frame(width: 6, height: 6)
                        }
                        Text(stat.label)
                            .lineLimit(1)
                    }
                    .font(.caption)
                    .foregroundStyle(Theme.text2)
                    Text(stat.value)
                        .font(.title2.weight(.semibold))
                        .foregroundStyle(Theme.text)
                        .lineLimit(1)
                        .minimumScaleFactor(0.6)
                    if let note = stat.note {
                        Text(note)
                            .font(.caption)
                            .foregroundStyle(tone(stat) ?? Theme.text3)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 10))
                .accessibilityElement(children: .combine)
            }
        }
    }

    private func tone(_ stat: StatTile) -> ThemeColor? {
        switch stat.tone {
        case "good": Theme.added
        case "bad": Theme.removed
        default: nil
        }
    }
}

/// A table: a header row on a sunken band, hairlines between rows, and
/// numbers to the right in even figures. One too wide for the column
/// scrolls sideways.
private struct TableView: View {
    let table: TableShow

    var body: some View {
        ViewThatFits(in: .horizontal) {
            grid
            ScrollView(.horizontal, showsIndicators: false) {
                grid.fixedSize(horizontal: true, vertical: false)
            }
        }
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Theme.border, lineWidth: 0.5))
        .clipShape(RoundedRectangle(cornerRadius: 10))
    }

    private var width: Int {
        max(table.columns.count, table.rows.map(\.count).max() ?? 0)
    }

    private var grid: some View {
        Grid(alignment: .leading, horizontalSpacing: 0, verticalSpacing: 0) {
            if !table.columns.isEmpty {
                GridRow {
                    ForEach(0..<width, id: \.self) { i in
                        cell(table.columns[safe: i] ?? "", column: i)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(Theme.text2)
                            .padding(.vertical, 7)
                    }
                }
                .background(Theme.sunken)
                Rectangle().fill(Theme.border).frame(height: 0.5).gridCellUnsizedAxes(.horizontal)
            }
            ForEach(Array(table.rows.enumerated()), id: \.offset) { r, row in
                GridRow {
                    ForEach(0..<width, id: \.self) { i in
                        cell(row[safe: i] ?? "", column: i)
                            .font(.footnote)
                            .foregroundStyle(Theme.text)
                            .padding(.vertical, 8)
                    }
                }
                if r < table.rows.count - 1 {
                    Rectangle().fill(Theme.separator).frame(height: 0.5).gridCellUnsizedAxes(.horizontal)
                }
            }
        }
    }

    private func cell(_ text: String, column: Int) -> some View {
        let numeric = table.numeric[safe: column] ?? false
        return Text(text)
            .monospacedDigit()
            .padding(.horizontal, 10)
            .frame(maxWidth: .infinity, alignment: numeric ? .trailing : .leading)
            .gridColumnAlignment(numeric ? .trailing : .leading)
    }
}

/// A chart in Swift Charts (MOB-141): bars (stacked, grouped, across),
/// lines, areas, dots and pies, in the Mac's palette, its plot as tall as
/// the Mac's.
struct PlotView: View {
    let plot: ChartPlot

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let title = plot.title {
                Text(title)
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(Theme.text)
            }
            if plot.mark == "arc" {
                pie
            } else {
                chart
            }
        }
    }

    // MARK: Pies

    private var pie: some View {
        Chart(Array(plot.marks.enumerated()), id: \.offset) { item in
            let mark = item.element
            SectorMark(
                angle: .value("Value", max(mark.value, 0)),
                innerRadius: plot.innerRadius.map { .fixed($0) } ?? .ratio(0),
                angularInset: 1
            )
            .foregroundStyle(by: .value("Key", key(mark)))
        }
        .chartForegroundStyleScale(domain: plot.keys, range: colours)
        .chartLegend(position: .trailing, alignment: .center)
        .frame(height: plot.height)
    }

    // MARK: Bars, lines, areas and dots

    private var chart: some View {
        Chart(Array(plot.marks.enumerated()), id: \.offset) { item in
            let mark = item.element
            content(mark)
        }
        .chartForegroundStyleScale(domain: plot.keys.isEmpty ? ["Value"] : plot.keys, range: colours)
        .chartLegend(plot.legend ? .visible : .hidden)
        .chartPlotStyle { area in
            area.frame(height: plot.height)
        }
        .modifier(XAxis(axis: plot.x))
        .modifier(YAxis(axis: plot.y))
    }

    @ChartContentBuilder
    private func content(_ mark: PlotMark) -> some ChartContent {
        switch plot.mark {
        case "bar":
            if plot.groups.isEmpty {
                bar(mark).foregroundStyle(by: .value("Key", key(mark)))
            } else {
                bar(mark)
                    .foregroundStyle(by: .value("Key", key(mark)))
                    .position(by: .value("Group", plot.groups[safe: mark.group ?? 0] ?? ""))
            }
        case "line":
            line(mark)
                .foregroundStyle(by: .value("Key", key(mark)))
                .lineStyle(StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round))
            if plot.point {
                point(mark, y: .value(mark.hi))
                    .foregroundStyle(by: .value("Key", key(mark)))
                    .symbolSize(30)
            }
        case "area":
            area(mark)
                .foregroundStyle(by: .value("Key", key(mark)))
                .opacity(0.85)
        default:
            point(mark, y: mark.y ?? .value(mark.hi))
                .foregroundStyle(by: .value("Key", key(mark)))
                .symbol(plot.mark == "square" ? BasicChartSymbolShape.square : BasicChartSymbolShape.circle)
                .symbolSize(plot.mark == "point" ? 24 : 40)
                .opacity(plot.mark == "point" ? 0.7 : 1)
        }
    }

    /// The series a mark is coloured as, or the one colour with none.
    private func key(_ mark: PlotMark) -> String {
        plot.keys[safe: mark.key] ?? "Value"
    }

    private var colours: [ThemeColor] {
        (plot.keys.isEmpty ? [""] : plot.keys).indices.map { Theme.series($0) }
    }

    private var xTitle: String { plot.x?.title ?? "x" }
    private var yTitle: String { plot.y?.title ?? "y" }

    /// A bar from `lo` to `hi`: up from its category, number or time, or
    /// across from its category.
    @ChartContentBuilder
    private func bar(_ mark: PlotMark) -> some ChartContent {
        if plot.horizontal {
            BarMark(
                xStart: .value(xTitle, mark.lo), xEnd: .value(xTitle, mark.hi),
                y: .value(yTitle, mark.at.category))
        } else {
            switch plot.x?.scale {
            case "time":
                BarMark(
                    x: .value(xTitle, date(mark.at.number)), yStart: .value(yTitle, mark.lo),
                    yEnd: .value(yTitle, mark.hi))
            case "linear":
                BarMark(
                    x: .value(xTitle, mark.at.number), yStart: .value(yTitle, mark.lo),
                    yEnd: .value(yTitle, mark.hi))
            default:
                BarMark(
                    x: .value(xTitle, mark.at.category), yStart: .value(yTitle, mark.lo),
                    yEnd: .value(yTitle, mark.hi))
            }
        }
    }

    @ChartContentBuilder
    private func line(_ mark: PlotMark) -> some ChartContent {
        switch plot.x?.scale {
        case "time":
            LineMark(
                x: .value(xTitle, date(mark.at.number)), y: .value(yTitle, mark.hi),
                series: .value("Key", key(mark)))
        case "linear":
            LineMark(x: .value(xTitle, mark.at.number), y: .value(yTitle, mark.hi), series: .value("Key", key(mark)))
        default:
            LineMark(x: .value(xTitle, mark.at.category), y: .value(yTitle, mark.hi), series: .value("Key", key(mark)))
        }
    }

    @ChartContentBuilder
    private func area(_ mark: PlotMark) -> some ChartContent {
        switch plot.x?.scale {
        case "time":
            AreaMark(
                x: .value(xTitle, date(mark.at.number)), yStart: .value(yTitle, mark.lo),
                yEnd: .value(yTitle, mark.hi), series: .value("Key", key(mark)))
        case "linear":
            AreaMark(
                x: .value(xTitle, mark.at.number), yStart: .value(yTitle, mark.lo), yEnd: .value(yTitle, mark.hi),
                series: .value("Key", key(mark)))
        default:
            AreaMark(
                x: .value(xTitle, mark.at.category), yStart: .value(yTitle, mark.lo), yEnd: .value(yTitle, mark.hi),
                series: .value("Key", key(mark)))
        }
    }

    /// A dot at `x` and `y`, each a category, a number or a time.
    @ChartContentBuilder
    private func point(_ mark: PlotMark, y: PlotPos) -> some ChartContent {
        let x = mark.at
        switch (plot.x?.scale, plot.y?.scale) {
        case ("band", "band"):
            PointMark(x: .value(xTitle, x.category), y: .value(yTitle, y.category))
        case ("band", _):
            PointMark(x: .value(xTitle, x.category), y: .value(yTitle, y.number))
        case ("time", "band"):
            PointMark(x: .value(xTitle, date(x.number)), y: .value(yTitle, y.category))
        case ("time", _):
            PointMark(x: .value(xTitle, date(x.number)), y: .value(yTitle, y.number))
        case (_, "band"):
            PointMark(x: .value(xTitle, x.number), y: .value(yTitle, y.category))
        default:
            PointMark(x: .value(xTitle, x.number), y: .value(yTitle, y.number))
        }
    }

    private func date(_ ms: Double) -> Date {
        Date(timeIntervalSince1970: ms / 1000)
    }
}

/// An axis's span, title and labels, as the Mac's chart has them: the
/// categories in their order, a span with zero in it unless the spec says
/// not, a share's ticks as percentages, and none where the spec hides it.
private struct XAxis: ViewModifier {
    let axis: PlotAxis?

    func body(content: Content) -> some View {
        titled(marked(scaled(content)))
            .chartXAxis(axis?.shown == false ? .hidden : .automatic)
    }

    @ViewBuilder private func scaled(_ content: Content) -> some View {
        if let axis, let categories = axis.categories, axis.scale == "band" {
            content.chartXScale(domain: categories)
        } else if let axis, axis.scale == "time", let from = axis.from, let to = axis.to {
            content.chartXScale(domain: Date(timeIntervalSince1970: from / 1000)...Date(timeIntervalSince1970: to / 1000))
        } else if let axis, axis.scale == "linear", let from = axis.from, let to = axis.to {
            content.chartXScale(domain: from...to)
        } else if let axis, axis.scale == "linear" {
            content.chartXScale(domain: .automatic(includesZero: axis.zero))
        } else {
            content
        }
    }

    @ViewBuilder private func marked(_ chart: some View) -> some View {
        if axis?.percent == true {
            chart.chartXAxis {
                AxisMarks { value in
                    AxisGridLine()
                    AxisValueLabel { Share(value: value) }
                }
            }
        } else {
            chart
        }
    }

    @ViewBuilder private func titled(_ chart: some View) -> some View {
        if let axis, axis.shown, let title = axis.title {
            chart.chartXAxisLabel(title)
        } else {
            chart
        }
    }
}

private struct YAxis: ViewModifier {
    let axis: PlotAxis?

    func body(content: Content) -> some View {
        titled(marked(scaled(content)))
            .chartYAxis(axis?.shown == false ? .hidden : .automatic)
    }

    @ViewBuilder private func scaled(_ content: Content) -> some View {
        if let axis, let categories = axis.categories, axis.scale == "band" {
            content.chartYScale(domain: categories)
        } else if let axis, axis.scale == "linear", let from = axis.from, let to = axis.to {
            content.chartYScale(domain: from...to)
        } else if let axis, axis.scale == "linear" {
            content.chartYScale(domain: .automatic(includesZero: axis.zero))
        } else {
            content
        }
    }

    /// The measure's ticks on the left, as the Mac's are.
    @ViewBuilder private func marked(_ chart: some View) -> some View {
        if axis?.percent == true {
            chart.chartYAxis {
                AxisMarks(position: .leading) { value in
                    AxisGridLine()
                    AxisValueLabel { Share(value: value) }
                }
            }
        } else if axis?.scale == "band" {
            chart
        } else {
            chart.chartYAxis {
                AxisMarks(position: .leading)
            }
        }
    }

    @ViewBuilder private func titled(_ chart: some View) -> some View {
        if let axis, axis.shown, let title = axis.title {
            chart.chartYAxisLabel(title, position: .topLeading)
        } else {
            chart
        }
    }
}

/// A share as a whole percentage: `25%`.
private struct Share: View {
    let value: AxisValue

    var body: some View {
        if let share = value.as(Double.self) {
            Text(share, format: .percent.precision(.fractionLength(0)))
        }
    }
}
