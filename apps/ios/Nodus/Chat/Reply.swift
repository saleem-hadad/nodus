import Foundation
import NodusKit
import Observation
import SwiftUI

/// What the composer sends a session, and how it stands (27 MOB-125…
/// MOB-131): words typed in at Claude's prompt while it's idle, queued while
/// it works or waits on the user, the queue's Send now, Edit and Remove,
/// Esc to stop it, and Continue past an error.
@MainActor @Observable
final class ReplyModel {
    let ref: ChatRef
    /// The field's words.
    var text = ""
    /// The field's caret, or what's selected in it: where spoken words go
    /// (CHAT-030).
    var selection: TextSelection?
    /// Why the last thing sent didn't go, over the field, until the next.
    private(set) var problem: String?
    /// Sent while Claude worked, until the chat has them (CHAT-052).
    private(set) var handed: [Handed] = []
    /// The error row `Continue` was pressed on: a row offers it once
    /// (CHAT-053).
    private(set) var continued: String?
    /// Each form's answers so far, by its id, kept while its row scrolls
    /// away (MOB-140).
    var drafts: [String: FormState] = [:]
    /// The forms answered from here, with what they sent, which show as
    /// answered until the chat has the answers (CHAT-007).
    private(set) var answered: [String: FormState] = [:]
    /// Claude shows a dialog in its terminal (CHAT-033, MOB-144): words
    /// typed in now would answer it, so they wait in the field, and only
    /// what would be queued goes.
    var asking = false

    @ObservationIgnored private let machine: MachineModel
    /// How many sends are on their way.
    private var going = 0
    /// The rows the chat had when it last changed, for what's handed.
    @ObservationIgnored private var seen: Set<String> = []

    /// Words typed in while Claude worked, which Claude takes at its next
    /// step: shown in the queue's box until the chat has them (CHAT-052).
    struct Handed: Identifiable, Equatable {
        let id = UUID()
        let text: String
        /// The chat's rows when it was sent: a message of the user's that
        /// isn't one of them is one Claude took.
        var before: Set<String>
    }

    /// Which queued prompts have `Send now` (CHAT-023, CHAT-049).
    enum SendNow {
        /// None: the session isn't running, or Claude is asking something,
        /// which the words would answer.
        case never
        /// The first: Claude is idle, stopped before its turn ended.
        case first
        /// Each: Claude works, and takes one at its next step.
        case any
    }

    init(ref: ChatRef, machine: MachineModel) {
        self.ref = ref
        self.machine = machine
    }

    private var card: SessionCard? {
        machine.card(ref.session, in: ref.project)
    }

    /// Claude's process is running.
    var live: Bool {
        card?.live == true
    }

    /// Claude is working on a turn: the stop button shows (MOB-128).
    var working: Bool {
        live && card?.status == .working
    }

    /// Claude is in a turn, working or waiting on the user: what's sent is
    /// queued (MOB-126).
    var busy: Bool {
        live && (card?.status == .working || card?.status == .waiting)
    }

    /// Something is on its way to the machine.
    var sending: Bool {
        going > 0
    }

    /// Nothing can be sent: the machine is away, so the chat is as it last
    /// was (MOB-132).
    var readOnly: Bool {
        machine.readOnly
    }

    /// The session's queued prompts, in the order they'll go (MOB-127).
    var queue: [QueuedPrompt] {
        machine.queues[ref.session] ?? []
    }

    /// What Send will do (MOB-125, CHAT-020).
    var placeholder: String {
        if card != nil, !live {
            "Message Claude to resume this session…"
        } else if busy {
            "Queue a message for when Claude is done…"
        } else {
            "Message Claude…"
        }
    }

    /// There are words to send.
    var ready: Bool {
        !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// Send is the stop button while Claude works and the field is empty
    /// (MOB-128); words typed meanwhile are queued with Send.
    var stops: Bool {
        working && !ready
    }

    var sendNow: SendNow {
        if !live || asking {
            .never
        } else if !busy {
            .first
        } else if working {
            .any
        } else {
            .never
        }
    }

    /// The queue box's head (CHAT-021, CHAT-023, CHAT-052): what it holds,
    /// then how its prompts go.
    var head: (title: String, detail: String) {
        if queue.isEmpty {
            ("Sent", "Claude reads it at its next step")
        } else if busy {
            ("Queued · \(queue.count)", "sent one at a time, as each turn ends")
        } else {
            ("Queued · \(queue.count)", "Claude stopped before its turn ended")
        }
    }

    /// Words said into the mic, put in at the caret (CHAT-030, MOB-129),
    /// which then follows them.
    func put(_ words: String) {
        var range: Range<String.Index>?
        if case .selection(let selected) = selection?.indices {
            range = selected
        }
        let (text, caret) = Spoken.insert(words, into: text, at: range)
        self.text = text
        selection = TextSelection(insertionPoint: text.index(text.startIndex, offsetBy: caret))
    }

    /// Reads the session's queue, which `queue` events keep from then on.
    func follow() async {
        await machine.readQueue(ref.session)
    }

    /// Send (MOB-126): the field's words go, or are queued while Claude
    /// is in a turn.
    func submit() {
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !words.isEmpty, !readOnly, holds() == false else { return }
        text = ""
        deliver(words, queued: busy)
    }

    /// `Send now` (CHAT-023, CHAT-049): out of the queue, and typed in at
    /// Claude's prompt, where a working Claude takes it at its next step.
    func sendNow(_ prompt: QueuedPrompt) {
        let rest = queue.filter { $0.id != prompt.id }
        let hand = working ? Handed(text: prompt.text, before: seen) : nil
        if let hand {
            handed.append(hand)
        }
        go(giveBack: prompt.text, handed: hand?.id) { [machine, ref] in
            try await machine.setQueue(rest, for: ref.session)
            try await machine.send(prompt.text, to: ref.session, in: ref.project)
        }
    }

    /// `Edit` (CHAT-021): out of the queue and back into the field, after
    /// any words already there.
    func edit(_ prompt: QueuedPrompt) {
        let typed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        text = typed.isEmpty ? prompt.text : "\(typed)\n\(prompt.text)"
        remove(prompt)
    }

    /// `Remove` (CHAT-021).
    func remove(_ prompt: QueuedPrompt) {
        let rest = queue.filter { $0.id != prompt.id }
        go { [machine, ref] in
            try await machine.setQueue(rest, for: ref.session)
        }
    }

    /// Stop (MOB-128): Esc into the terminal, as on the Mac.
    func stop() {
        go { [machine, ref] in
            try await machine.write("\u{1b}", to: ref.session)
        }
    }

    /// Whether an error row has `Continue` (CHAT-053, MOB-131): a passing
    /// one that's the chat's last, with Claude idle and nothing on its way,
    /// once.
    func offersContinue(_ error: ChatEntry.APIError, last: Bool) -> Bool {
        error.passing && last && continued != error.id && !sending && !busy && !readOnly && !asking
    }

    /// `Continue`: `Continue.` goes as typed words do.
    func carryOn(_ error: ChatEntry.APIError) {
        continued = error.id
        deliver("Continue.", queued: busy)
    }

    /// Send on a form (MOB-140, CHAT-027): its answers go to Claude as the
    /// Mac's `<nodus-answers>` envelope, typed in or queued as words are
    /// (MOB-126). The form shows them answered at once, and opens again,
    /// as it was filled in, if they don't go.
    func answer(_ questions: ChatEntry.Questions, _ state: FormState) {
        guard !readOnly, answered[questions.id] == nil, holds() == false else { return }
        let message: String
        do {
            message = try FormAnswers.message(to: questions.id, spec: questions.spec, state: state)
        } catch {
            problem = MachineModel.why(error)
            return
        }
        answered[questions.id] = state
        drafts[questions.id] = nil
        let queued = busy
        go(failed: { [weak self] in
            self?.answered[questions.id] = nil
            self?.drafts[questions.id] = state
        }) { [machine, ref] in
            if queued {
                try await machine.enqueue(message, for: ref.session)
            } else {
                try await machine.send(message, to: ref.session, in: ref.project)
            }
        }
    }

    /// The chat changed: a message of the user's it didn't have goes with
    /// what was handed with the same words, else the oldest (CHAT-052).
    func took(_ rows: [ChatRow]) {
        for row in rows where !handed.isEmpty {
            guard case .user(let user, _) = row.body, !user.queued else { continue }
            let after = handed.indices.filter { !handed[$0].before.contains(user.id) }
            guard let oldest = after.first else { continue }
            let words = Self.said(user.text)
            let at = after.first { Self.said(handed[$0].text) == words } ?? oldest
            handed.remove(at: at)
            for i in handed.indices {
                handed[i].before.insert(user.id)
            }
        }
        seen = Set(rows.map(\.id))
    }

    /// The session stopped: what was handed goes (CHAT-052).
    func stopped() {
        handed.removeAll()
    }

    /// CHAT-033: what would be typed in waits while Claude asks something
    /// in its terminal, and says why; what would be queued goes.
    private func holds() -> Bool {
        guard asking, !busy else { return false }
        problem = "Claude is asking something. Answer it first."
        return true
    }

    /// Words sent now or queued, as typed words go (MOB-126). If they
    /// don't go, they come back to an empty field.
    private func deliver(_ words: String, queued: Bool) {
        go(giveBack: words) { [machine, ref] in
            if queued {
                try await machine.enqueue(words, for: ref.session)
            } else {
                try await machine.send(words, to: ref.session, in: ref.project)
            }
        }
    }

    /// Runs one send. A failure says why over the field, gives `giveBack`
    /// back to the field when it's empty, takes what was handed out of the
    /// box at once (CHAT-052), and runs `failed`.
    private func go(
        giveBack: String? = nil, handed hand: UUID? = nil, failed: (() -> Void)? = nil,
        _ send: @escaping () async throws -> Void
    ) {
        problem = nil
        going += 1
        Task {
            defer { going -= 1 }
            do {
                try await send()
            } catch {
                problem = MachineModel.why(error)
                if let giveBack, !ready {
                    text = giveBack
                }
                handed.removeAll { $0.id == hand }
                failed?()
            }
        }
    }

    /// Words as said, spacing aside.
    private static func said(_ text: String) -> String {
        text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }
}
