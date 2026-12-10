import NodusKit
import SwiftUI

/// A form in the chat (27 MOB-140), with its answers kept by the chat's
/// reply while it's filled in, so a row that scrolls away keeps them.
/// Once answered, from here or anywhere (CHAT-007), it shows what was sent
/// and takes nothing more.
struct FormRow: View {
    let questions: ChatEntry.Questions
    let form: FormShow
    let reply: ReplyModel?

    var body: some View {
        FormCard(
            id: questions.id,
            form: form,
            answered: form.answered ?? reply?.answered[questions.id],
            state: Binding(
                get: { reply?.drafts[questions.id] ?? FormState(form) },
                set: { reply?.drafts[questions.id] = $0 }),
            canSend: reply != nil
        ) {
            reply?.answer(questions, reply?.drafts[questions.id] ?? FormState(form))
        }
        // No identifier on the card: it would stand in for its fields'. The
        // header has the form's.
    }
}

/// A form of questions as the Mac's asks it (FORM-002…FORM-020): each
/// question's choices lettered a, b, c…, round letters for one answer and
/// square for several, `Other / none of these` last and a note under them;
/// words for a written answer; the form's own notes with two questions or
/// more; and Send, in the form's words. On the raised surface with a
/// hairline, corners of 14 and the small shadow (CHAT-038).
struct FormCard: View {
    /// Its entry's id.
    let id: String
    let form: FormShow
    /// What was sent: the form shows it, and is read-only.
    let answered: FormState?
    @Binding var state: FormState
    /// It can send: its machine is here.
    let canSend: Bool
    let send: () -> Void
    /// The field with the keyboard: Send and `Done` put it away.
    @FocusState private var focus: FormField?

    private var readOnly: Bool {
        answered != nil || !canSend
    }

    /// What it shows: what was sent, or what's picked and written so far.
    private var shown: FormState {
        answered ?? state
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Text(form.title)
                    .font(.headline)
                    .foregroundStyle(Theme.text)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if answered != nil {
                    AnsweredBadge()
                }
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("chat-form-\(id)")
            ForEach(Array(form.questions.enumerated()), id: \.offset) { i, question in
                QuestionView(
                    index: i, question: question, state: $state, shown: shown, readOnly: readOnly, focus: $focus)
            }
            if form.notes, !readOnly || !shown.extra.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Additional notes")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(Theme.text2)
                    if readOnly {
                        SentWords(text: shown.extra)
                    } else {
                        FieldBox {
                            TextField("Anything else Claude should know", text: $state.extra, axis: .vertical)
                                .lineLimit(2...8)
                                .focused($focus, equals: .extra)
                                .accessibilityIdentifier("form-extra")
                        }
                    }
                }
            }
            if !readOnly {
                HStack {
                    Spacer()
                    Button {
                        focus = nil
                        send()
                    } label: {
                        Text(form.submit)
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(Theme.onAccent)
                            .padding(.horizontal, 16)
                            .frame(height: 36)
                            .background(Theme.accent, in: RoundedRectangle(cornerRadius: 10))
                            .contentShape(RoundedRectangle(cornerRadius: 10))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("form-send")
                }
            }
        }
        .padding(16)
        .background(Theme.elevated, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(Theme.border, lineWidth: 0.5))
        .shadow(color: .black.opacity(0.06), radius: 3, y: 1)
        .animation(.easeOut(duration: 0.18), value: answered != nil)
        .toolbar {
            // A written answer takes Return as a new line, so the keyboard
            // goes with Done.
            if focus != nil {
                ToolbarItemGroup(placement: .keyboard) {
                    Spacer()
                    Button("Done") { focus = nil }
                        .accessibilityIdentifier("form-done")
                }
            }
        }
    }
}

/// A form's fields, for the keyboard.
enum FormField: Hashable {
    case text(Int)
    case note(Int)
    case extra
}

/// One question: its tag, title and detail, then its choices and note, or
/// its words.
private struct QuestionView: View {
    let index: Int
    let question: FormQuestion
    @Binding var state: FormState
    let shown: FormState
    let readOnly: Bool
    var focus: FocusState<FormField?>.Binding

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                if let tag = question.tag {
                    Text(tag)
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(Theme.text2)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 5))
                        .overlay(RoundedRectangle(cornerRadius: 5).strokeBorder(Theme.border, lineWidth: 0.5))
                }
                Text(question.title)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Theme.text)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if question.multiple, !question.text {
                    Text("Pick any")
                        .font(.caption)
                        .foregroundStyle(Theme.text3)
                }
            }
            if let detail = question.detail {
                Text(detail)
                    .font(.footnote)
                    .foregroundStyle(Theme.text2)
            }
            if question.text {
                if readOnly {
                    SentWords(text: shown.texts[safe: index] ?? "")
                } else {
                    FieldBox {
                        TextField(question.placeholder, text: $state.texts[index], axis: .vertical)
                            .lineLimit(2...8)
                            .focused(focus, equals: .text(index))
                            .accessibilityIdentifier("form-text-\(index)")
                    }
                }
            } else {
                ForEach(Array(question.choices.enumerated()), id: \.offset) { c, choice in
                    ChoiceRow(
                        choice: choice, multiple: question.multiple, picked: shown.picked(index, c),
                        readOnly: readOnly
                    ) {
                        state.toggle(index, c, multiple: question.multiple)
                    }
                    .accessibilityIdentifier("form-choice-\(index)-\(c)")
                }
                note
            }
        }
    }

    /// A choice question's note: a field, or what was sent.
    @ViewBuilder private var note: some View {
        if readOnly {
            let note = (shown.notes[safe: index] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if !note.isEmpty {
                Text("Note: \(note)")
                    .font(.footnote)
                    .foregroundStyle(Theme.text2)
            }
        } else {
            FieldBox {
                TextField("Add a note (optional)", text: $state.notes[index])
                    .font(.footnote)
                    .focused(focus, equals: .note(index))
                    .submitLabel(.done)
                    .accessibilityIdentifier("form-note-\(index)")
            }
        }
    }
}

/// A choice: its letter, label, `Recommended` and detail, on the selected
/// surface with the accent's edge when picked (FORM-003…FORM-005).
/// Answered, the picks stand out and the rest step back.
private struct ChoiceRow: View {
    let choice: FormChoice
    let multiple: Bool
    let picked: Bool
    let readOnly: Bool
    let toggle: () -> Void

    var body: some View {
        let badge = RoundedRectangle(cornerRadius: multiple ? 6 : 11)
        let frame = RoundedRectangle(cornerRadius: 10)
        Button(action: toggle) {
            HStack(alignment: .top, spacing: 10) {
                Text(choice.letter)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(picked ? AnyShapeStyle(Theme.onAccent) : AnyShapeStyle(Theme.text2))
                    .frame(width: 22, height: 22)
                    .background(picked ? AnyShapeStyle(Theme.accent) : AnyShapeStyle(Theme.sunken), in: badge)
                    .overlay(badge.strokeBorder(picked ? AnyShapeStyle(.clear) : AnyShapeStyle(Theme.border), lineWidth: 0.5))
                VStack(alignment: .leading, spacing: 2) {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(choice.label)
                            .font(.subheadline.weight(.medium))
                            .foregroundStyle(Theme.text)
                        if choice.recommended {
                            Text("Recommended")
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(Theme.accent)
                                .padding(.horizontal, 7)
                                .padding(.vertical, 2)
                                .background(Theme.selected, in: Capsule())
                        }
                    }
                    if let detail = choice.detail {
                        Text(detail)
                            .font(.footnote)
                            .foregroundStyle(Theme.text2)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 2)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .background(picked ? AnyShapeStyle(Theme.selected) : AnyShapeStyle(.clear), in: frame)
            .overlay(
                frame.strokeBorder(
                    picked ? AnyShapeStyle(Theme.accent) : AnyShapeStyle(Theme.border), lineWidth: picked ? 1 : 0.5)
            )
            .contentShape(frame)
        }
        .buttonStyle(.plain)
        // Not `disabled`, which would dim the picks too.
        .allowsHitTesting(!readOnly)
        .opacity(readOnly && !picked ? 0.5 : 1)
        .animation(.easeOut(duration: 0.12), value: picked)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(picked ? .isSelected : [])
    }
}

/// A field in its frame: a hairline box on the raised surface.
private struct FieldBox<Field: View>: View {
    @ViewBuilder let field: Field

    var body: some View {
        field
            .font(.subheadline)
            .foregroundStyle(Theme.text)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(Theme.elevated, in: RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.border, lineWidth: 0.5))
    }
}

/// Words that were sent, in a sunken box; `Skipped` when there were none.
private struct SentWords: View {
    let text: String

    var body: some View {
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        Text(words.isEmpty ? "Skipped" : words)
            .font(.subheadline)
            .foregroundStyle(words.isEmpty ? Theme.text3 : Theme.text)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 8))
    }
}

/// `Answered`, with a tick (FORM-020).
private struct AnsweredBadge: View {
    var body: some View {
        Label {
            Text("Answered")
        } icon: {
            Image(systemName: "checkmark")
                .foregroundStyle(Theme.added)
        }
        .font(.caption.weight(.semibold))
        .foregroundStyle(Theme.text2)
        .labelStyle(.titleAndIcon)
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(Theme.sunken, in: Capsule())
    }
}

extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}
