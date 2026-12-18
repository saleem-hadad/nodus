import Foundation
import NodusKit
import SwiftUI
import Testing

@testable import Nodus

/// The repository, found from this file, as the simulator shares the Mac's
/// files.
let repository = URL(filePath: #filePath)
    .deletingLastPathComponent()  // NodusTests
    .deletingLastPathComponent()  // ios
    .deletingLastPathComponent()  // apps
    .deletingLastPathComponent()

func source(_ path: String) throws -> String {
    try String(contentsOf: repository.appending(path: path), encoding: .utf8)
}

/// `hex(0x…)` or `rgba(r, g, b, a)`, as tokens.rs writes a colour, or
/// `#rrggbb` or `rgba(…)`, as theme.css does.
func colour(_ text: Substring) -> RGBA? {
    if let hex = text.wholeMatch(of: /(?:hex\(0x|#)([0-9a-fA-F]{6})\)?/) {
        return RGBA(integerLiteral: UInt32(hex.1, radix: 16)!)
    }
    if let rgba = text.wholeMatch(of: /rgba\((\d+), (\d+), (\d+), ([\d.]+)\)/) {
        return .rgba(UInt8(rgba.1)!, UInt8(rgba.2)!, UInt8(rgba.3)!, Double(rgba.4)!)
    }
    return nil
}

/// `Tokens::LIGHT` and `Tokens::DARK`'s colours by field.
func tokens() throws -> (light: [String: RGBA], dark: [String: RGBA]) {
    let rust = try source("crates/nodus-ui-base/src/theme/tokens.rs")
    func fields(between start: String, and end: String) -> [String: RGBA] {
        guard let from = rust.range(of: start), let to = rust.range(of: end, range: from.upperBound..<rust.endIndex)
        else { return [:] }
        var found: [String: RGBA] = [:]
        for line in rust[from.upperBound..<to.lowerBound].split(separator: "\n") {
            if let field = line.wholeMatch(of: /\s*(\w+): (.+),/), let value = colour(field.2) {
                found[String(field.1)] = value
            }
        }
        return found
    }
    return (
        fields(between: "pub const LIGHT: Self = Self {", and: "pub const DARK"),
        fields(between: "pub const DARK: Self = Self {", and: "\n    };")
    )
}

/// `Tokens::LIGHT` and `Tokens::DARK`'s lists of colours, such as
/// `shape_fill: [hex(…), …]`, by field.
func tokenLists() throws -> (light: [String: [RGBA]], dark: [String: [RGBA]]) {
    let rust = try source("crates/nodus-ui-base/src/theme/tokens.rs")
    func lists(between start: String, and end: String) -> [String: [RGBA]] {
        guard let from = rust.range(of: start), let to = rust.range(of: end, range: from.upperBound..<rust.endIndex)
        else { return [:] }
        var found: [String: [RGBA]] = [:]
        var field: String?
        for line in rust[from.upperBound..<to.lowerBound].split(separator: "\n") {
            if let opening = line.wholeMatch(of: /\s*(\w+): \[/) {
                field = String(opening.1)
                found[field!] = []
            } else if line.wholeMatch(of: /\s*\],/) != nil {
                field = nil
            } else if let field, let value = colour(line.trimmingCharacters(in: .whitespaces).dropLast()[...]) {
                found[field, default: []].append(value)
            }
        }
        return found
    }
    return (
        lists(between: "pub const LIGHT: Self = Self {", and: "pub const DARK"),
        lists(between: "pub const DARK: Self = Self {", and: "\n    };")
    )
}

/// theme.css's `--nodus-…` colours, by the rest of their names; dark ones
/// fall back to light.
func css() throws -> (light: [String: RGBA], dark: [String: RGBA]) {
    let sheet = try source("crates/nodus-views/src/page/theme.css")
    let dark = sheet.range(of: "@media (prefers-color-scheme: dark)")!
    func variables(_ part: Substring) -> [String: RGBA] {
        var found: [String: RGBA] = [:]
        for line in part.split(separator: "\n") {
            if let variable = line.wholeMatch(of: /\s*--nodus-([\w-]+): (.+);/), let value = colour(variable.2) {
                found[String(variable.1)] = value
            }
        }
        return found
    }
    let light = variables(sheet[..<dark.lowerBound])
    return (light, light.merging(variables(sheet[dark.upperBound...])) { $1 })
}

/// `VisualTheme::light()` and `dark()`'s palettes, series by series.
func palette() throws -> (light: [RGBA], dark: [RGBA]) {
    let rust = try source("crates/nodus-visual/src/scene.rs")
    func hues(after start: String) -> [RGBA] {
        guard let from = rust.range(of: start), let list = rust.range(of: "palette: [", range: from.upperBound..<rust.endIndex),
            let end = rust.range(of: "]", range: list.upperBound..<rust.endIndex)
        else { return [] }
        return rust[list.upperBound..<end.lowerBound].matches(of: /0x([0-9a-fA-F]{6})/).map {
            RGBA(integerLiteral: UInt32($0.1, radix: 16)!)
        }
    }
    return (hues(after: "pub fn light() -> Self"), hues(after: "pub fn dark() -> Self"))
}

@Suite("The board's theme as SwiftUI colours")
struct ThemeTests {
    /// MOB-195: every colour is the Mac's, in both appearances, so a change
    /// there that isn't made here fails.
    @Test func everyColourIsTheMacs() throws {
        let rust = try tokens()
        let lists = try tokenLists()
        let sheet = try css()
        let chart = try palette()
        #expect(rust.light.count > 40 && rust.dark.count > 40)
        #expect(lists.light["shape_fill"]?.count == 6 && lists.dark["shape_words"]?.count == 6)
        #expect(chart.light.count == 8 && chart.dark.count == 8)
        for (name, theme) in Theme.all {
            let (light, dark): (RGBA?, RGBA?) =
                switch theme.source {
                case .tokens(let field): (rust.light[field], rust.dark[field])
                case .tokensList(let field, let i): (lists.light[field]?[safe: i], lists.dark[field]?[safe: i])
                case .css(let variable): (sheet.light[variable], sheet.dark[variable])
                case .chart(let i): (chart.light[safe: i], chart.dark[safe: i])
                }
            #expect(theme.light == light, "\(name) in light is \(theme.light), not \(light.map(\.description) ?? "missing")")
            #expect(theme.dark == dark, "\(name) in dark is \(theme.dark), not \(dark.map(\.description) ?? "missing")")
        }
    }

    /// The views' page theme and the app's tokens agree where both have a
    /// colour, so taking each from either is the same.
    @Test func thePageThemeAgreesWithTheTokens() throws {
        let rust = try tokens()
        let sheet = try css()
        let same = [
            "text": "text_primary", "text-2": "text_secondary", "text-3": "text_tertiary", "accent": "accent",
            "working": "status_working", "waiting": "status_waiting", "done": "status_done", "border": "border",
        ]
        for (variable, field) in same {
            #expect(sheet.light[variable] == rust.light[field], "\(variable)")
            #expect(sheet.dark[variable] == rust.dark[field], "\(variable)")
        }
    }

    /// A project's colour is the front of its folder on the Mac.
    @Test func projectColoursAreTheFolders() throws {
        let rust = try source("crates/nodus-ui-base/src/components/folder_icon.rs")
        var found = 0
        for hues in rust.matches(of: /FolderColor::(\w+) => hues\(0x\w{6}, 0x\w{6}, 0x\w{6}, 0x(\w{6}), 0x\w{6}\)/) {
            let name = FolderColor(rawValue: hues.1.lowercased())
            #expect(Theme.folders[name] == RGBA(integerLiteral: UInt32(hues.2, radix: 16)!), "\(name.rawValue)")
            found += 1
        }
        #expect(found == 8)
        #expect(Theme.folders.count == 8)
        #expect(Theme.folder("teal") == Theme.folders[.graphite])
    }

    /// MOB-202: a frame is its folder's back, a note's paper its folder's
    /// top over the paper, as the Mac mixes it (spec 10's list), and a
    /// shape's colours follow `InkColor.all`.
    @Test func theBoardsColoursAreTheMacs() throws {
        let rust = try source("crates/nodus-ui-base/src/components/folder_icon.rs")
        var found = 0
        for hues in rust.matches(of: /FolderColor::(\w+) => hues\(0x\w{6}, 0x(\w{6}), 0x(\w{6}), 0x\w{6}, 0x\w{6}\)/) {
            let name = FolderColor(rawValue: hues.1.lowercased())
            #expect(Theme.frameHues[name] == RGBA(integerLiteral: UInt32(hues.2, radix: 16)!), "\(name.rawValue)")
            #expect(Theme.folderTops[name] == RGBA(integerLiteral: UInt32(hues.3, radix: 16)!), "\(name.rawValue)")
            found += 1
        }
        #expect(found == 8)
        let papers = try source("crates/nodus-ui-board/src/board/cards/paper.rs")
        var mixed = 0
        for paper in papers.matches(of: /\(FolderColor::(\w+), 0x(\w{6}), 0x(\w{6})\)/) {
            let name = FolderColor(rawValue: paper.1.lowercased())
            #expect(Theme.paper(name).light == RGBA(integerLiteral: UInt32(paper.2, radix: 16)!), "\(name.rawValue)")
            #expect(Theme.paper(name).dark == RGBA(integerLiteral: UInt32(paper.3, radix: 16)!), "\(name.rawValue)")
            mixed += 1
        }
        #expect(mixed == 8)
        #expect(Theme.linkLine(.graphite) == Theme.link)
        #expect(Theme.linkLine(.blue) == Theme.shapeEdges[4])
        #expect(Theme.ink("teal") == Theme.inkGraphite)
    }

    @Test func aColourFollowsTheAppearance() {
        var environment = EnvironmentValues()
        environment.colorScheme = .light
        #expect(Theme.window.resolve(in: environment) == RGBA(integerLiteral: 0xf5f5f4).resolved)
        environment.colorScheme = .dark
        #expect(Theme.window.resolve(in: environment) == RGBA(integerLiteral: 0x1e1e20).resolved)
        #expect(Theme.text.dark.description == "rgba(255, 255, 255, 0.9)")
        #expect(Theme.accent.light.description == "#007aff")
    }

    /// Lucide's sparkles fills its square and stays inside it, whatever its
    /// size.
    @Test func theSparkleFitsItsSquare() {
        for side in [14.0, 24.0, 96.0] {
            let square = CGRect(x: 10, y: 20, width: side, height: side)
            let drawn = SparkleShape().path(in: square).boundingRect
            let unit = side / 24
            // The star reaches 2.81 units from the top and the left, the
            // plus 2 from the top and 22 across, the dot 22 down and 2 across.
            #expect(abs(drawn.minX - (square.minX + 2 * unit)) < 0.01 * side)
            #expect(abs(drawn.minY - (square.minY + 2 * unit)) < 0.01 * side)
            #expect(abs(drawn.maxX - (square.minX + 22 * unit)) < 0.01 * side)
            #expect(abs(drawn.maxY - (square.minY + 22 * unit)) < 0.01 * side)
        }
    }
}
