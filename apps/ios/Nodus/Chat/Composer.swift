import NodusKit
import SwiftUI

/// The composer under a chat (27 MOB-125…MOB-128): the queue above the
/// field, why a send didn't go, then the field with Send, which is the stop
/// button while Claude works and the field is empty. The keyboard's return
/// is a new line; with a hardware keyboard, Return sends, ⇧Return is a new
/// line and Esc stops Claude (MOB-212).
struct Composer: View {
    @Bindable var reply: ReplyModel
    let mic: MicModel
    /// The field has the keyboard: the chat puts it away when tapped.
    var focused: FocusState<Bool>.Binding
    /// A tap on the mic (MOB-129).
    let speak: () -> Void
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(spacing: 8) {
            if !reply.queue.isEmpty || !reply.handed.isEmpty {
                QueueBox(reply: reply) {
                    focused.wrappedValue = true
                }
                .transition(.opacity.combined(with: .offset(y: 6)))
            }
            if let problem = reply.problem {
                Text(problem)
                    .font(.footnote)
                    .foregroundStyle(Theme.waiting)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
                    .accessibilityIdentifier("chat-reply-problem")
            }
            if let problem = mic.problem {
                micProblem(problem)
            }
            pill
        }
        .padding(.horizontal, 12)
        .padding(.top, 6)
        .padding(.bottom, 8)
        // As wide as the chat's column on an iPad's wide detail.
        .frame(maxWidth: 760)
        .frame(maxWidth: .infinity)
        .background(Theme.window)
        .animation(.easeOut(duration: 0.18), value: reply.queue)
        .animation(.easeOut(duration: 0.18), value: reply.handed)
    }

    /// The field, lifted off the chat a little more while it has the
    /// keyboard (CHAT-041), with Send or stop at its end.
    private var pill: some View {
        HStack(alignment: .bottom, spacing: 6) {
            TextField(reply.placeholder, text: $reply.text, selection: $reply.selection, axis: .vertical)
                .lineLimit(1...6)
                .font(.body)
                .foregroundStyle(Theme.text)
                .tint(Theme.accent.color)
                .focused(focused)
                .padding(.vertical, 6)
                .frame(minHeight: 32)
                .accessibilityIdentifier("chat-field")
                .onKeyPress(.return, phases: .down) { press in
                    guard !press.modifiers.contains(.shift) else { return .ignored }
                    reply.submit()
                    return .handled
                }
                .onKeyPress(.escape) {
                    // VOICE-041: Esc cancels a recording first.
                    if mic.phase == .recording {
                        mic.cancel()
                        return .handled
                    }
                    guard reply.working else { return .ignored }
                    reply.stop()
                    return .handled
                }
            MicButton(mic: mic, action: speak)
            if reply.stops {
                StopButton { reply.stop() }
                    .transition(.scale(scale: 0.85).combined(with: .opacity))
            } else {
                SendButton(ready: reply.ready, queues: reply.busy) { reply.submit() }
                    .transition(.scale(scale: 0.85).combined(with: .opacity))
            }
        }
        .animation(.easeOut(duration: 0.15), value: reply.stops)
        .padding(.leading, 16)
        .padding(.trailing, 6)
        .padding(.vertical, 6)
        .background(Theme.elevated, in: RoundedRectangle(cornerRadius: 22))
        .overlay(
            RoundedRectangle(cornerRadius: 22)
                .strokeBorder(focused.wrappedValue ? Theme.borderStrong : Theme.border, lineWidth: 0.5)
        )
        .shadow(
            color: .black.opacity(focused.wrappedValue ? 0.1 : 0.05), radius: focused.wrappedValue ? 10 : 6, y: 2
        )
        .animation(.easeOut(duration: 0.16), value: focused.wrappedValue)
    }
}

extension Composer {
    /// Why the mic couldn't (MOB-130), with `Open Settings` when the
    /// microphone isn't allowed.
    fileprivate func micProblem(_ problem: MicModel.Problem) -> some View {
        HStack(spacing: 8) {
            Text(problem.text)
                .font(.footnote)
                .foregroundStyle(Theme.text2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("chat-mic-problem")
            if problem.settings {
                Button("Open Settings") {
                    if let settings = URL(string: UIApplication.openSettingsURLString) {
                        openURL(settings)
                    }
                }
                .font(.footnote.weight(.medium))
                .buttonStyle(.borderless)
                .tint(Theme.accent.color)
                .fixedSize()
                .accessibilityIdentifier("chat-mic-settings")
            }
        }
        .padding(.horizontal, 12)
    }
}

/// Send (CHAT-041): the accent once there's something to send, grey while
/// the field is empty. While Claude is in a turn it queues.
private struct SendButton: View {
    let ready: Bool
    let queues: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: "arrow.up")
                .font(.system(size: 15, weight: .bold))
                .foregroundStyle(ready ? Theme.onAccent : Theme.text3)
                .frame(width: 32, height: 32)
                .background(ready ? Theme.accent : Theme.pressed, in: Circle())
                .scaleEffect(ready ? 1 : 0.94)
                .animation(.spring(duration: 0.3, bounce: 0.3), value: ready)
        }
        .buttonStyle(.plain)
        .disabled(!ready)
        .accessibilityLabel(queues ? "Queue" : "Send")
        .accessibilityIdentifier("chat-send")
    }
}

/// Stop (MOB-128, CHAT-041): a solid round button with a square on it.
private struct StopButton: View {
    let action: () -> Void
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        Button(action: action) {
            RoundedRectangle(cornerRadius: 2.5)
                .fill(scheme == .dark ? Theme.elevated.color : .white)
                .frame(width: 11, height: 11)
                .frame(width: 32, height: 32)
                .background(Theme.text, in: Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Stop Claude")
        .accessibilityIdentifier("chat-stop")
    }
}

/// The prompts waiting for the turn to end, above the field (MOB-127,
/// CHAT-021, CHAT-023, CHAT-049), under what was sent while Claude worked
/// and hasn't reached the chat yet (CHAT-052). Each is on one line, with
/// what it carries (CHAT-071).
private struct QueueBox: View {
    let reply: ReplyModel
    /// A prompt went back into the field.
    let edited: () -> Void

    var body: some View {
        let queue = reply.queue
        let head = reply.head
        VStack(alignment: .leading, spacing: 1) {
            HStack(spacing: 6) {
                Text(head.title)
                    .fontWeight(.semibold)
                    .foregroundStyle(Theme.text2)
                Text(head.detail)
                    .foregroundStyle(Theme.text3)
                    .lineLimit(1)
            }
            .font(.caption)
            .padding(.horizontal, 6)
            .padding(.bottom, 3)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("chat-queue-head")
            ForEach(reply.handed) { handed in
                Row {
                    Tile { Image(systemName: "arrow.up").font(.system(size: 9, weight: .bold)) }
                    Words(text: handed.text)
                    if !queue.isEmpty {
                        Text("Sent · at Claude’s next step")
                            .font(.caption)
                            .foregroundStyle(Theme.text3)
                            .lineLimit(1)
                            .fixedSize()
                    }
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("chat-sent")
            }
            ForEach(Array(queue.enumerated()), id: \.element.id) { n, prompt in
                Row {
                    Tile { Text("\(n + 1)").font(.system(size: 10.5, weight: .semibold)) }
                    Words(text: prompt.text)
                        .accessibilityIdentifier("chat-q-\(prompt.id)")
                    if reply.sendNow == .any || (n == 0 && reply.sendNow == .first) {
                        Action("Send now", id: "chat-q-now-\(prompt.id)") { reply.sendNow(prompt) }
                            .accessibilityHint(
                                reply.working ? "Claude reads it at its next step" : "Claude reads it now")
                    }
                    Action("Edit", id: "chat-q-edit-\(prompt.id)") {
                        reply.edit(prompt)
                        edited()
                    }
                    Action("Remove", id: "chat-q-x-\(prompt.id)") { reply.remove(prompt) }
                }
                .transition(.opacity)
            }
        }
        .padding(6)
        .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 16))
        .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(Theme.separator, lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("chat-queue")
    }

    private struct Row<Content: View>: View {
        @ViewBuilder let content: Content

        var body: some View {
            HStack(spacing: 8) {
                content
            }
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .frame(minHeight: 30)
        }
    }

    /// The number, or the arrow of what was sent, on a small round tile.
    private struct Tile<Content: View>: View {
        @ViewBuilder let content: Content

        var body: some View {
            content
                .foregroundStyle(Theme.text2)
                .frame(width: 18, height: 18)
                .background(Theme.hover, in: Circle())
        }
    }

    private struct Words: View {
        let text: String

        var body: some View {
            Text(queuedLine(message: text))
                .font(.subheadline)
                .foregroundStyle(Theme.text)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    /// Send now, Edit or Remove: quiet words, tall enough for a finger.
    private struct Action: View {
        let title: String
        let id: String
        let action: () -> Void

        init(_ title: String, id: String, action: @escaping () -> Void) {
            self.title = title
            self.id = id
            self.action = action
        }

        var body: some View {
            Button(action: action) {
                Text(title)
                    .font(.footnote.weight(.medium))
                    .foregroundStyle(Theme.text2)
                    .padding(.horizontal, 5)
                    .frame(minHeight: 30)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .fixedSize()
            .accessibilityIdentifier(id)
        }
    }
}
