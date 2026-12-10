import NodusKit
import Observation
import SwiftUI

/// Claude's dialog in a session's terminal, while its chat is open (27
/// MOB-144…MOB-149): a permission ask, a question or a picker, read off the
/// session's screen. The sheet comes up with each new dialog and goes when
/// it leaves the screen; closed by hand, it waits in the chat's header.
@MainActor @Observable
final class DialogModel {
    let ref: ChatRef
    /// The dialog on the session's screen, if one shows.
    private(set) var dialog: ScreenDialog?
    /// The sheet is up.
    var showing = false
    /// A pick or a key is on its way.
    private(set) var sending = false
    /// Why the last pick didn't go, until the next.
    private(set) var problem: String?

    @ObservationIgnored private let machine: MachineModel
    @ObservationIgnored private var screen: SessionScreen?

    init(ref: ChatRef, machine: MachineModel) {
        self.ref = ref
        self.machine = machine
    }

    /// Follows the session's screen until the task that runs it is
    /// cancelled: the chat closed, the session stopped, or its machine went
    /// away (MOB-077).
    func follow() async {
        let screen = machine.screen(ref.project, ref.session)
        self.screen = screen
        for await dialog in screen.dialogs {
            show(dialog)
        }
        screen.close()
        if self.screen === screen {
            self.screen = nil
            show(nil)
        }
    }

    /// The screen as text, for `Show terminal` (MOB-147).
    var lines: ScreenLines? {
        screen?.lines
    }

    /// An option's button (MOB-146): the keys that pick it, from the dialog
    /// as it shows now.
    func pick(_ option: ScreenOption) async {
        await send { try await $0.pick(option.label) }
    }

    /// `Cancel`, or `Esc` on a dialog with no options read (MOB-146,
    /// MOB-148).
    func cancel() async {
        await send { try await $0.cancel() }
    }

    /// `Return` on a dialog with no options read (MOB-148).
    func confirm() async {
        await send { try await $0.confirm() }
    }

    private func send(_ keys: (SessionScreen) async throws -> String) async {
        guard let screen, !sending else { return }
        problem = nil
        sending = true
        defer { sending = false }
        do {
            if try await keys(screen).isEmpty {
                problem = "Claude’s question changed. Have another look."
            }
        } catch {
            problem = MachineModel.why(error)
        }
    }

    /// A new dialog brings the sheet up; the same one changing keeps it as
    /// it is, and one that goes takes it away (MOB-149).
    private func show(_ next: ScreenDialog?) {
        let new = next.map { Self.same($0, as: dialog) == false } ?? false
        dialog = next
        if next == nil {
            showing = false
            problem = nil
        } else if new {
            showing = true
            problem = nil
        }
    }

    /// Two reads of one dialog: what it asks and its options, whichever is
    /// picked.
    private static func same(_ one: ScreenDialog, as other: ScreenDialog?) -> Bool {
        guard let other else { return false }
        return one.question == other.question && one.options.map(\.label) == other.options.map(\.label)
    }
}

/// The `Claude needs you` sheet (MOB-144): what Claude asks, from its
/// terminal's screen, its options as buttons, and the screen itself, read
/// only, behind `Show terminal`.
struct DialogSheet: View {
    let model: DialogModel
    @State private var terminal = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 8) {
                    HStack(spacing: 8) {
                        Circle().fill(Theme.waiting).frame(width: 8, height: 8)
                        Text("Claude needs you")
                            .font(.headline)
                            .foregroundStyle(Theme.text)
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("dialog-title")
                    Spacer()
                    // MOB-149: closed by hand, it waits in the chat's header.
                    Button {
                        model.showing = false
                    } label: {
                        Image(systemName: "xmark")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(Theme.text2)
                            .frame(width: 30, height: 30)
                            .background(Theme.sunken, in: Circle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Later")
                    .accessibilityIdentifier("dialog-close")
                }
                if let dialog = model.dialog {
                    Question(lines: dialog.question)
                    choices(dialog)
                    if let problem = model.problem {
                        Text(problem)
                            .font(.footnote)
                            .foregroundStyle(Theme.waiting)
                            .accessibilityIdentifier("dialog-problem")
                    }
                }
                showTerminal
            }
            .padding(20)
            .frame(maxWidth: 560, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .background(Theme.window)
        .accessibilityIdentifier("dialog")
    }

    /// The options as buttons, then `Cancel` where Esc cancels it; a dialog
    /// with no options read has `Return` and `Esc` (MOB-146, MOB-148).
    @ViewBuilder private func choices(_ dialog: ScreenDialog) -> some View {
        VStack(spacing: 8) {
            if dialog.options.isEmpty {
                Choice(label: "Return", detail: "", index: 0, disabled: model.sending) {
                    Task { await model.confirm() }
                }
                Choice(label: "Esc", detail: "", index: 1, disabled: model.sending) {
                    Task { await model.cancel() }
                }
            } else {
                ForEach(Array(dialog.options.enumerated()), id: \.offset) { n, option in
                    Choice(label: option.label, detail: option.detail, index: n, disabled: model.sending) {
                        Task { await model.pick(option) }
                    }
                }
                if dialog.cancels {
                    Button("Cancel") {
                        Task { await model.cancel() }
                    }
                    .disabled(model.sending)
                    .foregroundStyle(Theme.text2)
                    .padding(.top, 4)
                    .accessibilityIdentifier("dialog-cancel")
                }
            }
        }
        .frame(maxWidth: .infinity)
    }

    /// The screen behind the question, read only (MOB-147).
    private var showTerminal: some View {
        VStack(alignment: .leading, spacing: 10) {
            Button {
                withAnimation(.easeOut(duration: 0.2)) { terminal.toggle() }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .rotationEffect(.degrees(terminal ? 90 : 0))
                    Text(terminal ? "Hide terminal" : "Show terminal")
                }
                .font(.subheadline)
                .foregroundStyle(Theme.text2)
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("dialog-show-terminal")
            if terminal {
                TimelineView(.periodic(from: .now, by: 1)) { _ in
                    if let lines = model.lines {
                        TerminalText(lines: lines)
                    }
                }
            }
        }
        .padding(.top, 4)
    }
}

/// What the dialog asks, line by line as the screen has it: a line set in
/// further, such as a command, in the monospaced font.
private struct Question: View {
    let lines: [String]

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                if line.isEmpty {
                    Spacer().frame(height: 8)
                } else if line.hasPrefix(" ") {
                    Text(line.trimmingCharacters(in: .whitespaces))
                        .font(.system(.callout, design: .monospaced))
                        .foregroundStyle(Theme.text)
                        .padding(.leading, 12)
                } else {
                    Text(line)
                        .font(.body)
                        .foregroundStyle(Theme.text)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("dialog-question")
    }
}

/// One option's button: its words, and what shows under them.
private struct Choice: View {
    let label: String
    let detail: String
    let index: Int
    let disabled: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 2) {
                Text(label)
                    .font(.body.weight(.medium))
                    .foregroundStyle(Theme.text)
                if !detail.isEmpty {
                    Text(detail)
                        .font(.footnote)
                        .foregroundStyle(Theme.text2)
                }
            }
            .multilineTextAlignment(.leading)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .background(Theme.elevated, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Theme.border, lineWidth: 0.5))
            .contentShape(RoundedRectangle(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .opacity(disabled ? 0.5 : 1)
        .accessibilityIdentifier("dialog-option-\(index)")
    }
}

/// The session's screen as text, in the monospaced font at the session's
/// own columns, scaled to fit the sheet's width (MOB-147).
private struct TerminalText: View {
    let lines: ScreenLines
    /// The width it has, inside its padding.
    @State private var width: CGFloat = 0

    /// A monospaced glyph's advance, as a share of the font's size, with a
    /// little to spare for glyphs drawn from another font, such as a rule's.
    private static let advance: CGFloat = 0.62

    var body: some View {
        let font = Font.system(size: max(3, width / (CGFloat(max(lines.cols, 1)) * Self.advance)), design: .monospaced)
        // Each row on a line of its own, never wrapped: a row a touch too
        // wide is cut at the edge, and the rows stay in line.
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(lines.lines.enumerated()), id: \.offset) { _, line in
                Text(line.isEmpty ? " " : line)
                    .font(font)
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                    .fixedSize()
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .clipped()
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .padding(10)
        .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 10))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(lines.lines.joined(separator: "\n"))
        .accessibilityIdentifier("dialog-terminal")
    }
}
