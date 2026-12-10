import NodusKit
import SwiftUI

/// The board's colours, light and dark, as the Mac has them (27 MOB-195):
/// `Tokens::LIGHT` and `Tokens::DARK` in crates/nodus-ui/src/theme/tokens.rs,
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

    /// A project's colour, the same in both appearances: the front of its
    /// folder on the Mac (`folder_hues(…).front_bottom` in
    /// crates/nodus-ui/src/components/folder_icon.rs). A colour this version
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
