import Foundation
import NodusKit
import Observation

/// A session's chat while it's open (27 MOB-120…MOB-123): read from its
/// machine every 250 ms while the session runs and every 2 s while it
/// doesn't (MOB-121), the newest 60 entries at first and 60 more at each
/// `Load earlier` (MOB-122). On a machine that's away, it's the chat as it
/// was last read, from the machine's snapshot (MOB-132).
@MainActor @Observable
final class ChatModel {
    /// How many entries show at first, and how many more each `Load
    /// earlier` shows.
    static let page = 60

    let ref: ChatRef
    private(set) var rows: [ChatRow] = []
    /// How many entries the chat has, shown or not.
    private(set) var total = 0
    /// How many entries are shown.
    private(set) var shownCount = 0
    /// The chat's last entry, which an error row has to be for Continue
    /// (CHAT-053).
    private(set) var lastEntry: String?
    /// It has rows to show, from its machine or its snapshot.
    private(set) var loaded = false
    /// What it shows came from the machine, not from its snapshot.
    private(set) var live = false
    /// Why the last read failed, until one works.
    private(set) var problem: String?
    /// The machine can't read chats out: a server from before SRV-166.
    private(set) var unsupported = false
    /// Goes up with every change to the rows, for following the newest.
    private(set) var version = 0
    /// Rows that came in while the chat was up, which move in (MOB-123);
    /// the ones it opened with are already there.
    private(set) var fresh: Set<String> = []

    @ObservationIgnored private var count = ChatModel.page
    @ObservationIgnored private let machine: MachineModel
    @ObservationIgnored private var chat: SessionChat?

    init(ref: ChatRef, machine: MachineModel) {
        self.ref = ref
        self.machine = machine
        if let saved = machine.savedChat(ref.session) {
            show(saved, arriving: false)
        }
    }

    /// There are older entries than those shown, to load.
    var hasEarlier: Bool {
        live && total > shownCount
    }

    /// Reads the chat until the task that runs it is cancelled: at once,
    /// then at the session's pace. Nothing is read while the machine isn't
    /// connected; the snapshot shows meanwhile.
    func follow() async {
        while !Task.isCancelled {
            if !machine.readOnly {
                await read()
            }
            let running = machine.card(ref.session, in: ref.project)?.live == true
            try? await Task.sleep(for: running ? .milliseconds(250) : .seconds(2))
        }
    }

    /// Shows 60 more of the entries read.
    func loadEarlier() {
        guard hasEarlier, let chat else { return }
        count += Self.page
        if let page = try? chat.newest(count) {
            show(page, arriving: false)
        }
    }

    /// The row has moved in: it's drawn as it is from now on.
    func arrived(_ id: String) {
        fresh.remove(id)
    }

    /// Keeps what it shows in the machine's snapshot, for when the machine
    /// is away (MOB-132).
    func keep() {
        guard live, let chat, let page = try? chat.newest(Self.page) else { return }
        machine.keepChat(page, for: ref.session)
    }

    private func read() async {
        let chat = self.chat ?? machine.chat(ref.project, ref.session)
        self.chat = chat
        do {
            let changed = try await chat.read()
            if changed || !live {
                let first = !live
                show(try chat.newest(count), arriving: live)
                live = true
                if first {
                    keep()
                }
            }
            problem = nil
            unsupported = false
        } catch MachineError.Call(_, let message) where ChatCall.unknown(message) {
            unsupported = true
        } catch {
            problem = MachineModel.why(error)
        }
    }

    private func show(_ page: ChatPage, arriving: Bool) {
        let rows = ChatRow.make(page.entries, shown: page.shown, shows: page.shows)
        if arriving {
            let before = Set(self.rows.map(\.id))
            fresh.formUnion(rows.map(\.id).filter { !before.contains($0) })
        }
        self.rows = rows
        total = page.total
        shownCount = page.entries.count
        lastEntry = page.entries.last?.id
        loaded = true
        version += 1
    }
}

/// `session:chat` on a machine from before it (SRV-166).
enum ChatCall {
    /// Whether a failed `session:chat` says the machine doesn't know it: a
    /// server from before turns down a call it doesn't know as one the app
    /// keeps to itself (SRV-025), as the Mac's chat reads it.
    static func unknown(_ message: String) -> Bool {
        message == "Not available on a server"
    }
}
