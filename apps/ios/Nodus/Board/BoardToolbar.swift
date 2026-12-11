import NodusKit
import SwiftUI

/// MOB-226: the iPad's small toolbar down the board's leading edge, clear
/// of Fit, the others' avatars and the board's own words: `Pointer`,
/// `Note`, `Shape` (the Mac's kinds), `Pen`, then `Undo`. With `Pen`
/// picked, the Mac's ink colours follow it, and a tap on `Pen` again turns
/// the eraser on or off, as Pencil's double-tap does (MOB-231).
struct BoardToolbar: View {
    @Bindable var editor: BoardEditor
    let canUndo: Bool
    let undo: () -> Void

    /// The Mac's shape picker (`SHAPE_KINDS`), and words on their own.
    static let shapes: [(kind: String, name: String, symbol: String)] = [
        ("rect", "Rectangle", "rectangle"),
        ("ellipse", "Ellipse", "circle"),
        ("diamond", "Diamond", "diamond"),
        ("cylinder", "Database", "cylinder"),
        ("parallelogram", "Input / output", "parallelogram"),
        ("hexagon", "Hexagon", "hexagon"),
        ("text", "Text", "textformat"),
    ]

    var body: some View {
        VStack(spacing: 2) {
            tool(.pointer, "Pointer", symbol: "cursorarrow", id: "board-tool-pointer")
            tool(.note, "Note", symbol: "note.text", id: "board-tool-note")
            Menu {
                ForEach(Self.shapes, id: \.kind) { shape in
                    Button {
                        editor.tool = .shape(shape.kind)
                    } label: {
                        Label(shape.name, systemImage: shape.symbol)
                    }
                    .accessibilityIdentifier("board-shape-\(shape.kind)")
                }
            } label: {
                icon("square.on.circle", picked: isShape)
            }
            .accessibilityLabel("Shape")
            .accessibilityIdentifier("board-tool-shape")
            Button {
                if editor.tool == .pen {
                    editor.erasing.toggle()
                } else {
                    editor.tool = .pen
                }
            } label: {
                icon(editor.erasing ? "eraser" : "pencil.tip", picked: editor.tool == .pen || editor.erasing)
            }
            .accessibilityLabel(editor.erasing ? "Eraser" : "Pen")
            .accessibilityIdentifier("board-tool-pen")
            if editor.tool == .pen {
                ForEach(InkColor.all, id: \.self) { color in
                    Button {
                        editor.inkColor = color
                        editor.erasing = false
                    } label: {
                        Circle()
                            .fill(Theme.ink(color))
                            .frame(width: 16, height: 16)
                            .padding(3)
                            .overlay(Circle().stroke(Theme.accent, lineWidth: editor.inkColor == color ? 2 : 0))
                            .frame(width: 40, height: 28)
                    }
                    .accessibilityLabel(color.rawValue.capitalized)
                    .accessibilityIdentifier("board-ink-\(color.rawValue)")
                }
            }
            Divider().frame(width: 22).padding(.vertical, 4)
            Button(action: undo) {
                icon("arrow.uturn.backward", picked: false)
            }
            .disabled(!canUndo)
            .accessibilityLabel("Undo")
            .accessibilityIdentifier("board-undo")
        }
        .padding(.horizontal, 4)
        .padding(.vertical, 6)
        .background(.regularMaterial, in: Capsule())
        .tint(Theme.text.color)
    }

    private var isShape: Bool {
        if case .shape = editor.tool { true } else { false }
    }

    private func tool(_ tool: BoardEditor.Tool, _ name: String, symbol: String, id: String) -> some View {
        Button {
            editor.tool = tool
            editor.erasing = false
        } label: {
            icon(symbol, picked: editor.tool == tool && !editor.erasing)
        }
        .accessibilityLabel(name)
        .accessibilityIdentifier(id)
        .accessibilityAddTraits(editor.tool == tool ? .isSelected : [])
    }

    private func icon(_ symbol: String, picked: Bool) -> some View {
        Image(systemName: symbol)
            .font(.system(size: 17, weight: .medium))
            .frame(width: 40, height: 36)
            .foregroundStyle(picked ? Theme.accent.color : Theme.text.color)
            .background(picked ? Theme.accent.color.opacity(0.14) : .clear, in: RoundedRectangle(cornerRadius: 10))
    }
}
