import NodusKit
import SwiftUI

/// The board's colours, light and dark, as the Mac has them (27 MOB-195):
/// `Tokens::LIGHT` and `Tokens::DARK` in crates/nodus-ui-base/src/theme/tokens.rs,
/// and the views' crates/nodus-views/src/page/theme.css. Surfaces and words
/// are neutral; colour is for what means something (a project's colour, a
/// session's status, Claude). NodusTests read both files and check every
/// colour here against them.
enum Theme {
    // Surfaces
    static let window = ThemeColor(.tokens("bg_window"), light: 0xf5f5f4, dark: 0x1e1e20)
    static let canvas = ThemeColor(.tokens("bg_canvas"), light: 0xf3f3f1, dark: 0x19191b)
    static let canvasDot = ThemeColor(.tokens("canvas_dot"), light: .rgba(0, 0, 0, 0.13), dark: .rgba(255, 255, 255, 0.11))
    static let elevated = ThemeColor(.tokens("bg_elevated"), light: 0xffffff, dark: 0x2a2a2d)
    static let sunken = ThemeColor(.tokens("bg_sunken"), light: .rgba(0, 0, 0, 0.035), dark: .rgba(255, 255, 255, 0.04))
    static let hover = ThemeColor(.tokens("bg_hover"), light: .rgba(0, 0, 0, 0.05), dark: .rgba(255, 255, 255, 0.07))
    static let pressed = ThemeColor(.tokens("bg_pressed"), light: .rgba(0, 0, 0, 0.09), dark: .rgba(255, 255, 255, 0.12))
    static let selected = ThemeColor(.tokens("bg_selected"), light: .rgba(0, 122, 255, 0.14), dark: .rgba(10, 132, 255, 0.24))

    // Words
    static let text = ThemeColor(.tokens("text_primary"), light: .rgba(0, 0, 0, 0.88), dark: .rgba(255, 255, 255, 0.9))
    static let text2 = ThemeColor(.tokens("text_secondary"), light: .rgba(0, 0, 0, 0.56), dark: .rgba(255, 255, 255, 0.58))
    static let text3 = ThemeColor(.tokens("text_tertiary"), light: .rgba(0, 0, 0, 0.36), dark: .rgba(255, 255, 255, 0.36))
    static let onAccent = ThemeColor(.tokens("text_on_accent"), light: 0xffffff, dark: 0xffffff)

    // Lines
    static let border = ThemeColor(.tokens("border"), light: .rgba(0, 0, 0, 0.1), dark: .rgba(255, 255, 255, 0.1))
    static let borderStrong = ThemeColor(.tokens("border_strong"), light: .rgba(0, 0, 0, 0.18), dark: .rgba(255, 255, 255, 0.18))
    static let separator = ThemeColor(.tokens("separator"), light: .rgba(0, 0, 0, 0.07), dark: .rgba(255, 255, 255, 0.07))

    // The accent: the primary button, focus and selection.
    static let accent = ThemeColor(.tokens("accent"), light: 0x007aff, dark: 0x0a84ff)
    static let focusRing = ThemeColor(.tokens("focus_ring"), light: .rgba(0, 122, 255, 0.5), dark: .rgba(10, 132, 255, 0.55))

    // A session's status.
    static let working = ThemeColor(.tokens("status_working"), light: 0xff9500, dark: 0xff9f0a)
    static let waiting = ThemeColor(.tokens("status_waiting"), light: 0xff3b30, dark: 0xff453a)
    static let done = ThemeColor(.tokens("status_done"), light: 0x007aff, dark: 0x0a84ff)

    // Diffs
    static let added = ThemeColor(.tokens("diff_add"), light: 0x2da44e, dark: 0x3fb950)
    static let removed = ThemeColor(.tokens("diff_del"), light: 0xcf222e, dark: 0xf85149)

    // The board's notes, ink and links.
    static let notePaper = ThemeColor(.tokens("note_paper"), light: 0xffffff, dark: 0xb4b4b8)
    static let noteInk = ThemeColor(.tokens("note_ink"), light: .rgba(0, 0, 0, 0.82), dark: .rgba(0, 0, 0, 0.82))
    static let inkGraphite = ThemeColor(.tokens("ink_graphite"), light: 0x1d1d1f, dark: 0xf2f2f4)
    static let inkRed = ThemeColor(.tokens("ink_red"), light: 0xff3b30, dark: 0xff453a)
    static let inkOrange = ThemeColor(.tokens("ink_orange"), light: 0xff9500, dark: 0xff9f0a)
    static let inkGreen = ThemeColor(.tokens("ink_green"), light: 0x28cd41, dark: 0x32d74b)
    static let inkBlue = ThemeColor(.tokens("ink_blue"), light: 0x007aff, dark: 0x0a84ff)
    static let inkPurple = ThemeColor(.tokens("ink_purple"), light: 0xaf52de, dark: 0xbf5af2)
    static let link = ThemeColor(.tokens("link_line"), light: 0xa3a3aa, dark: 0x74747c)

    // Claude's colour (spec 15): the sparkle's, and only for what Claude does.
    static let sparkle = ThemeColor(.css("sparkle"), light: 0xbf5af2, dark: 0xbf5af2)

    // Searches' glyphs in the chat (CHAT-047), not Claude's sparkle.
    static let purple = ThemeColor(.css("purple"), light: 0x8250df, dark: 0xa371f7)

    /// A chart's series, first series first (MOB-141): `VisualTheme`'s
    /// palette in crates/nodus-visual/src/scene.rs, eight hues ordered so
    /// neighbours stay apart for colour-blind readers, stepped for the dark
    /// surface. A chart has at most eight series.
    static let series: [ThemeColor] = [
        (0x2a78d6, 0x3987e5), (0xeb6834, 0xd95926), (0x1baf7a, 0x199e70), (0xeda100, 0xc98500),
        (0xe87ba4, 0xd55181), (0x008300, 0x1f9a1f), (0x4a3aa7, 0x9085e9), (0xe34948, 0xe66767),
    ].enumerated().map { i, hues in
        ThemeColor(.chart(i), light: RGBA(integerLiteral: hues.0), dark: RGBA(integerLiteral: hues.1))
    }

    /// Series `i`'s colour, the first one's past the palette's end.
    static func series(_ i: Int) -> ThemeColor {
        series.indices.contains(i) ? series[i] : series[0]
    }

    /// Every colour above, by its name here.
    static let all: [(name: String, color: ThemeColor)] = [
        ("window", window), ("canvas", canvas), ("canvasDot", canvasDot), ("elevated", elevated),
        ("sunken", sunken), ("hover", hover), ("pressed", pressed), ("selected", selected), ("text", text),
        ("text2", text2), ("text3", text3), ("onAccent", onAccent), ("border", border),
        ("borderStrong", borderStrong), ("separator", separator), ("accent", accent), ("focusRing", focusRing),
        ("working", working), ("waiting", waiting), ("done", done), ("added", added), ("removed", removed),
        ("notePaper", notePaper), ("noteInk", noteInk), ("inkGraphite", inkGraphite), ("inkRed", inkRed),
        ("inkOrange", inkOrange), ("inkGreen", inkGreen), ("inkBlue", inkBlue), ("inkPurple", inkPurple),
        ("link", link), ("sparkle", sparkle), ("purple", purple),
    ] + series.enumerated().map { ("series\($0)", $1) }
        + shapeFills.enumerated().map { ("shapeFill\($0)", $1) }
        + shapeEdges.enumerated().map { ("shapeEdge\($0)", $1) }
        + shapeWords.enumerated().map { ("shapeWords\($0)", $1) }

    /// A project's colour, the same in both appearances: the front of its
    /// folder on the Mac (`folder_hues(…).front_bottom` in
    /// crates/nodus-ui-base/src/components/folder_icon.rs). A colour this version
    /// doesn't know is graphite.
    static func folder(_ color: FolderColor) -> RGBA {
        folders[color] ?? folders[.graphite]!
    }

    static let folders: [FolderColor: RGBA] = [
        .blue: 0x2da4f3,
        .purple: 0xa77beb,
        .pink: 0xf074aa,
        .red: 0xf76760,
        .orange: 0xfba343,
        .yellow: 0xf9cb45,
        .green: 0x5dcd6b,
        .graphite: 0x9a9aa0,
    ]

    // The board (27 MOB-202), as the Mac draws it.

    /// The top of a folder's front, which a note's paper is tinted with:
    /// `folder_hues(…).front_top`.
    static let folderTops: [FolderColor: RGBA] = [
        .blue: 0x6dd0fc,
        .purple: 0xc8a2f7,
        .pink: 0xfba0c8,
        .red: 0xff9189,
        .orange: 0xffc374,
        .yellow: 0xffe27a,
        .green: 0x93e19c,
        .graphite: 0xbdbdc2,
    ]

    /// A frame's colour, the same in both appearances: the back of its
    /// folder (`folder_hues(…).back_bottom`, FRAME-001).
    static let frameHues: [FolderColor: RGBA] = [
        .blue: 0x1d8be0,
        .purple: 0x8b5bd9,
        .pink: 0xe0508f,
        .red: 0xe0443e,
        .orange: 0xee8420,
        .yellow: 0xe6b020,
        .green: 0x3db352,
        .graphite: 0x76767b,
    ]

    static func frame(_ color: FolderColor) -> RGBA {
        frameHues[color] ?? frameHues[.graphite]!
    }

    /// A note's paper (`paper()` in crates/nodus-ui-board/src/board/cards/paper.rs):
    /// its folder's top, 72 % of it over the paper, in 8-bit channels.
    static func paper(_ color: FolderColor) -> ThemeColor {
        let top = folderTops[color] ?? folderTops[.graphite]!
        func mixed(_ paper: RGBA) -> RGBA {
            let mix = { (a: UInt8, b: UInt8) in UInt8((Double(a) * 0.72 + Double(b) * 0.28).rounded()) }
            return RGBA(
                red: mix(top.red, paper.red), green: mix(top.green, paper.green), blue: mix(top.blue, paper.blue),
                alpha: 1)
        }
        return ThemeColor(.tokens("note_paper"), light: mixed(notePaper.light), dark: mixed(notePaper.dark))
    }

    /// A shape's soft fill, its edge, and a text shape's words, in
    /// `InkColor.all`'s order (SHAPE-013): `shape_fill`, `shape_edge` and
    /// `shape_words` in tokens.rs.
    static let shapeFills: [ThemeColor] = shapes(
        "shape_fill",
        light: [0xffffff, 0xfde4e1, 0xfeecd6, 0xe1f4e4, 0xe1edfe, 0xefe4fb],
        dark: [0x2c2c30, 0x432826, 0x43341f, 0x223a28, 0x213450, 0x382a48])
    static let shapeEdges: [ThemeColor] = shapes(
        "shape_edge",
        light: [0xc4c4ca, 0xef7f75, 0xf2a94a, 0x62bd77, 0x5f99ef, 0xb383e4],
        dark: [0x5c5c63, 0xc4625a, 0xc99447, 0x58a86a, 0x5389d6, 0x9c72c6])
    static let shapeWords: [ThemeColor] = shapes(
        "shape_words",
        light: [.rgba(0, 0, 0, 0.88), 0xd0342a, 0xb86a0a, 0x25893b, 0x0a66d6, 0x9447c4],
        dark: [.rgba(255, 255, 255, 0.9), 0xff7f75, 0xffb347, 0x5fd677, 0x5aa5ff, 0xcc84f2])

    private static func shapes(_ field: String, light: [RGBA], dark: [RGBA]) -> [ThemeColor] {
        zip(light, dark).enumerated().map { ThemeColor(.tokensList(field, $0), light: $1.0, dark: $1.1) }
    }

    /// Where `color` is in the shapes' lists; graphite for one this
    /// version doesn't know.
    static func shapeIndex(_ color: InkColor) -> Int {
        InkColor.all.firstIndex(of: color) ?? 0
    }

    /// Ink in `color`.
    static func ink(_ color: InkColor) -> ThemeColor {
        switch color {
        case .red: inkRed
        case .orange: inkOrange
        case .green: inkGreen
        case .blue: inkBlue
        case .purple: inkPurple
        default: inkGraphite
        }
    }

    /// A link in `color`: graphite is the link line, and the others their
    /// shape edge (crates/nodus-ui-board/src/board/overlays/ink/mod.rs).
    static func linkLine(_ color: InkColor) -> ThemeColor {
        color == .graphite ? link : shapeEdges[shapeIndex(color)]
    }
}

/// One of the theme's colours, in each appearance. It's a `ShapeStyle`, so
/// it goes straight into `foregroundStyle`, `background` and `fill`, and
/// follows the appearance it's drawn in.
struct ThemeColor: Hashable, Sendable, ShapeStyle {
    /// Where the Mac keeps it.
    let source: Source
    let light: RGBA
    let dark: RGBA

    enum Source: Hashable, Sendable {
        /// A field of `Tokens` in tokens.rs.
        case tokens(String)
        /// One of a list field's colours in tokens.rs, by its place.
        case tokensList(String, Int)
        /// A `--nodus-…` variable of theme.css, by the rest of its name.
        case css(String)
        /// A chart's series colour in `VisualTheme`'s palette, by its place
        /// (crates/nodus-visual/src/scene.rs).
        case chart(Int)
    }

    init(_ source: Source, light: RGBA, dark: RGBA) {
        self.source = source
        self.light = light
        self.dark = dark
    }

    func resolve(in environment: EnvironmentValues) -> Color.Resolved {
        (environment.colorScheme == .dark ? dark : light).resolved
    }

    /// As a `Color`, for the few places that take nothing else.
    var color: Color {
        Color(uiColor: UIColor { $0.userInterfaceStyle == .dark ? dark.uiColor : light.uiColor })
    }
}

/// A colour as CSS writes it: `#rrggbb`, or `rgba(r, g, b, a)`.
struct RGBA: Hashable, Sendable, ExpressibleByIntegerLiteral, CustomStringConvertible, ShapeStyle {
    var red: UInt8
    var green: UInt8
    var blue: UInt8
    var alpha: Double

    /// `rgba(r, g, b, a)`.
    static func rgba(_ red: UInt8, _ green: UInt8, _ blue: UInt8, _ alpha: Double) -> RGBA {
        RGBA(red: red, green: green, blue: blue, alpha: alpha)
    }

    /// `0xrrggbb`, opaque.
    init(integerLiteral rgb: UInt32) {
        self.init(red: UInt8(rgb >> 16 & 0xff), green: UInt8(rgb >> 8 & 0xff), blue: UInt8(rgb & 0xff), alpha: 1)
    }

    init(red: UInt8, green: UInt8, blue: UInt8, alpha: Double) {
        self.red = red
        self.green = green
        self.blue = blue
        self.alpha = alpha
    }

    var resolved: Color.Resolved {
        Color.Resolved(
            colorSpace: .sRGB, red: Float(red) / 255, green: Float(green) / 255, blue: Float(blue) / 255,
            opacity: Float(alpha))
    }

    func resolve(in _: EnvironmentValues) -> Color.Resolved {
        resolved
    }

    var uiColor: UIColor {
        UIColor(red: CGFloat(red) / 255, green: CGFloat(green) / 255, blue: CGFloat(blue) / 255, alpha: alpha)
    }

    var description: String {
        alpha == 1
            ? String(format: "#%02x%02x%02x", red, green, blue)
            : "rgba(\(red), \(green), \(blue), \(alpha))"
    }
}
