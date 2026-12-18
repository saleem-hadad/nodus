import Foundation
import NodusKit
import Observation

/// The board machines the app talks to (27 MOB-101): each one the phone
/// paired with (MOB-010…), kept between launches, and the ones a debug build
/// is given at launch (MOB-196).
@MainActor @Observable
final class Machines {
    private(set) var all: [MachineModel] = []
    private let store: MachineStore

    init(store: MachineStore = .app, dev: [DevMachine] = []) {
        self.store = store
        for dev in dev where !all.contains(where: { $0.id == dev.url }) {
            let saved = SavedMachine(
                url: dev.url, name: URL(string: dev.url)?.host(percentEncoded: false) ?? dev.url, kind: .server,
                pairedAt: .now)
            all.append(MachineModel(saved: saved, token: dev.token, paired: false, store: store))
        }
        for (saved, token) in store.machines() where !all.contains(where: { $0.id == saved.url }) {
            all.append(model(saved, token: token))
        }
    }

    func machine(_ id: MachineModel.ID) -> MachineModel? {
        all.first { $0.id == id }
    }

    /// The machines the phone paired with, not a debug build's.
    var paired: [MachineModel] {
        all.filter(\.paired)
    }

    /// Every machine can't be reached: most likely, Tailscale is off on
    /// this phone.
    var allAway: Bool {
        !all.isEmpty && all.allSatisfy(\.away)
    }

    /// What needs you on every machine, longest waiting first (MOB-103). An
    /// away machine's stay as they last were (MOB-111).
    var needs: [NeedRow] {
        NeedRow.all(all.map { ($0, $0.needs ?? []) })
    }

    /// Every Claude session working now, on any machine (MOB-109).
    var working: [WorkingRow] {
        all.flatMap(\.working)
    }

    /// The Mac that turns what's said on the phone into words (MOB-038,
    /// MOB-129): the session's own machine when it's a Mac, else another
    /// Mac it can reach. None when no Mac can be reached: servers have no
    /// key to transcribe with.
    func voice(for machine: MachineModel) -> MachineModel? {
        if machine.kind == .mac, !machine.readOnly {
            return machine
        }
        return all.first { $0.kind == .mac && !$0.readOnly }
    }

    /// Asks every machine again at once (MOB-117).
    func refresh() async {
        await withTaskGroup(of: Void.self) { group in
            for machine in all {
                group.addTask { await machine.refresh() }
            }
        }
    }

    /// Keeps a machine the phone just paired with (MOB-014), with its new
    /// token in the Keychain (MOB-018). One it already had, by its URL,
    /// takes the new token. On a server, the old device is revoked first,
    /// with its own token, so it doesn't linger in Devices (MOB-020).
    func pair(url: String, name: String, kind: MachineKind, token: String) async {
        let saved = SavedMachine(url: url, name: name, kind: kind, pairedAt: .now)
        if let old = machine(url) {
            if old.kind == .server {
                await old.revokeThisDevice()
            }
            old.close()
        }
        store.keep(token: token, for: url)
        let fresh = model(saved, token: token)
        if let at = all.firstIndex(where: { $0.id == url }) {
            all[at] = fresh
        } else {
            all.append(fresh)
        }
        saveList()
    }

    /// Forgets a machine and its token on this phone (MOB-019). A server it
    /// can reach revokes this device first. A Mac's phones are removed in
    /// its own Settings → Phones (MOB-056).
    func remove(_ machine: MachineModel) async {
        if machine.kind == .server {
            await machine.revokeThisDevice()
        }
        machine.close()
        all.removeAll { $0 === machine }
        if machine.paired {
            store.forgetToken(for: machine.id)
        }
        store.forgetSnapshot(for: machine.id)
        saveList()
    }

    private func model(_ saved: SavedMachine, token: String) -> MachineModel {
        let model = MachineModel(saved: saved, token: token, paired: true, store: store)
        model.changed = { [weak self] in self?.saveList() }
        return model
    }

    private func saveList() {
        store.save(paired.map(\.saved))
    }
}

/// One board machine, a Mac or a server, kept connected, with what it last
/// said: its hello, its projects and their counts, what needs you there,
/// and the boards the phone read. A machine it can't reach shows what it
/// said last, from its snapshot (MOB-102, MOB-111).
@MainActor @Observable
final class MachineModel: Identifiable {
    nonisolated let id: String
    /// Kept between launches: a machine the phone paired with, not a debug
    /// build's.
    let paired: Bool
    private(set) var saved: SavedMachine
    private(set) var status: MachineStatus
    private(set) var hello: Hello?
    /// Its projects as it lists them, archived ones too; nil until it has
    /// answered, or a snapshot has.
    private(set) var projects: [Project]?
    private(set) var stats: [String: ProjectStats] = [:]
    /// What needs you here (MOB-060), oldest first; nil until it has
    /// answered, or a snapshot has.
    private(set) var needs: [Need]?
    /// It doesn't know `needs:list`: a server from before (MOB-070).
    private(set) var needsUnknown = false
    /// The boards read so far, by project: of the projects where something
    /// works (MOB-109), and of the ones opened (MOB-116).
    private(set) var boards: [String: BoardSnapshot] = [:]
    /// Those boards' rails as the Rails tab shows them (MOB-180), by
    /// project; a board whose rails couldn't be read has none here.
    private(set) var rails: [String: [RailGlance]] = [:]
    /// Those boards as the Board tab draws them (MOB-200), by project.
    private(set) var scenes: [String: BoardScene] = [:]
    /// Who else is on each of its boards, by project (MOB-205): a server
    /// says, and only while the phone has a board of it open.
    private(set) var peers: [String: [PresencePeer]] = [:]
    /// Who's in each of its boards' calls, by project (MOB-241): a server
    /// says, for every project the phone watches, and again as it changes.
    private(set) var calls: [String: CallRoster] = [:]
    /// When each session's turn began, as the phone saw it start: the
    /// machine doesn't say (MOB-109).
    private(set) var turnStarted: [String: Date] = [:]
    /// The chats opened, as they last showed, by session (MOB-132).
    private(set) var chats: [String: SavedChat] = [:]
    /// The prompts queued for the sessions whose chats were opened
    /// (MOB-127), kept by `queue` events.
    private(set) var queues: [String: [QueuedPrompt]] = [:]
    /// Why the last ask failed, until one works.
    private(set) var problem: String?
    /// What it shows came from its last snapshot, not from it.
    private(set) var fromSnapshot = false
    /// Its name, kind or last seen changed, so the list is saved again.
    @ObservationIgnored var changed: (() -> Void)?

    /// The boards being read, each with whether it was asked for again
    /// meanwhile.
    @ObservationIgnored private var reading: [String: Bool] = [:]
    /// The boards as their machine last answered `board:load`, or as the
    /// iPad last changed them, by project: what a change is made on
    /// (MOB-228).
    @ObservationIgnored private var boardJSON: [String: String] = [:]
    /// How many changes the iPad has made on each board: a read begun
    /// before one doesn't put the board back as it was.
    @ObservationIgnored private var changeCount: [String: Int] = [:]
    /// The iPad's own changes to each board, newest last, each as the calls
    /// that take it back (MOB-233).
    private(set) var undos: [String: [[BoardCall]]] = [:]
    /// The boards' pictures fetched so far, by name (MOB-202): a name is
    /// never used for other bytes.
    @ObservationIgnored private var pictures: [String: Data] = [:]
    nonisolated private let connection: MachineConnection
    private let store: MachineStore

    init(saved: SavedMachine, token: String, paired: Bool, store: MachineStore) {
        id = saved.url
        self.saved = saved
        self.paired = paired
        self.store = store
        connection = MachineConnection(url: saved.url, token: token)
        status = connection.status
        hello = connection.hello
        if let snapshot = store.snapshot(for: saved.url) {
            projects = snapshot.projects
            stats = snapshot.stats
            needs = snapshot.needs
            boards = snapshot.boards ?? [:]
            rails = snapshot.rails ?? [:]
            scenes = snapshot.scenes ?? [:]
            chats = snapshot.chats ?? [:]
            hello = hello ?? snapshot.hello
            fromSnapshot = true
        }
        let updates = connection.updates
        Task { [weak self] in
            for await update in updates {
                self?.hear(update)
            }
        }
    }

    deinit {
        connection.close()
    }

    /// Its name, as its hello says it or as the link named it.
    var name: String {
        hello?.name ?? saved.name
    }

    /// `Mac` or `Server`: from its hello, or from where the link put it.
    var kind: MachineKind {
        hello?.kind ?? saved.kind
    }

    var lastSeen: Date? {
        saved.lastSeen
    }

    /// It can't be reached (MOB-111): asleep, off, or out of the phone's
    /// tailnet. A machine that turned the token down isn't away: the phone
    /// was removed there.
    var away: Bool {
        status.state == .offline && !status.tokenRefused
    }

    /// Nothing that changes anything is offered (MOB-112): it isn't
    /// connected, so what shows is its snapshot.
    var readOnly: Bool {
        status.state != .connected
    }

    /// The projects to list: not archived, in the order the Mac's grid
    /// has them.
    var listed: [Project] {
        ProjectOrder.listed(projects ?? [])
    }

    func project(_ id: Project.ID) -> Project? {
        projects?.first { $0.id == id }
    }

    /// A project's sessions as the Sessions tab lists them (MOB-116), or nil
    /// until its board has been read.
    func sessions(of project: Project.ID) -> [SessionCard]? {
        boards[project].map { SessionOrder.listed($0.cards) }
    }

    /// A session's card, from its project's board once that's been read.
    func card(_ session: String, in project: Project.ID) -> SessionCard? {
        boards[project]?.cards.first { $0.sessionId == session }
    }

    /// A project's rails as the Rails tab shows them (MOB-180), or nil
    /// until its board has been read, or when they couldn't be.
    func rails(of project: Project.ID) -> [RailGlance]? {
        rails[project]
    }

    /// A project's board as the Board tab draws it (MOB-200), or nil
    /// before it's read.
    func scene(of project: Project.ID) -> BoardScene? {
        scenes[project]
    }

    /// MOB-206: says this phone has `project`'s board open, looking at
    /// `viewport`, or none; only a server's boards have presence.
    func show(board project: Project.ID?, viewport: BoardViewport?) {
        guard kind == .server else { return }
        if project == nil {
            peers = [:]
        }
        connection.presence(project: project, viewport: viewport)
    }

    /// A board's picture by the name its shape keeps (MOB-202), from the
    /// machine (`GET /api/files/<name>`), kept once fetched; nil when it
    /// can't be had.
    func picture(_ name: String) async -> Data? {
        if let kept = pictures[name] {
            return kept
        }
        guard let file = try? await connection.download(name), file.status == 200 else { return nil }
        pictures[name] = file.body
        return file.body
    }

    /// It's a server from before rails (MOB-185).
    var noRails: Bool {
        RailsTab.noRails(hello)
    }

    /// Settles a ticket that needs you (MOB-183): Retry, or Mark done, its
    /// rail moving on. Its board is read again at once; `board-changed`
    /// would read it too (MOB-184).
    func settle(_ ticket: String, in project: Project.ID, by settling: Settling) async throws {
        switch settling {
        case .retry: try await connection.retry(ticket: ticket, in: project)
        case .markDone: try await connection.markDone(ticket: ticket, in: project)
        }
        await readBoard(project)
    }

    /// A session's chat, read from this machine (MOB-120).
    func chat(_ project: Project.ID, _ session: String) -> SessionChat {
        SessionChat(connection, projectId: project, sessionId: session)
    }

    /// A session's screen on this machine, opened as it is, for Claude's
    /// dialogs (MOB-145); close it when the chat closes (MOB-077).
    func screen(_ project: Project.ID, _ session: String) -> SessionScreen {
        SessionScreen(connection, projectId: project, sessionId: session)
    }

    /// A chat as it last showed, while its machine is away (MOB-132).
    func savedChat(_ session: String) -> ChatPage? {
        chats[session]?.page
    }

    /// Keeps a chat's newest rows in the snapshot, for when the machine is
    /// away (MOB-132): the 20 opened most recently.
    func keepChat(_ page: ChatPage, for session: String) {
        chats[session] = SavedChat(page: page, savedAt: .now)
        let oldest = chats.sorted { $0.value.savedAt < $1.value.savedAt }.prefix(max(0, chats.count - 20))
        for (old, _) in oldest {
            chats[old] = nil
        }
        keepSnapshot()
    }

    /// Its Claude sessions working now (MOB-109), project by project in the
    /// order they're listed, from the boards it has read.
    var working: [WorkingRow] {
        listed.flatMap { project in
            (boards[project.id]?.cards ?? [])
                .filter(\.workingNow)
                .map { WorkingRow(machine: self, project: project, card: $0, since: turnStarted[$0.sessionId]) }
        }
    }

    /// Asks for the projects, their counts and what needs you again, and
    /// watches them all (MOB-101), so their sessions' status comes as it
    /// changes; then reads the boards where something works. What it
    /// answers is the machine's snapshot from now on.
    func refresh() async {
        do {
            async let projects = connection.call("projects:list", as: [Project].self)
            async let stats = connection.call("projects:stats", as: [String: ProjectStats].self)
            let (listed, counted) = try await (projects, stats)
            self.projects = listed
            self.stats = counted
            problem = nil
            fromSnapshot = false
            connection.watch(listed.map(\.id))
            seen()
        } catch {
            // A snapshot stands in for a machine that can't answer.
            if !fromSnapshot {
                problem = Self.why(error)
            }
            return
        }
        await refreshNeeds()
        await readWorkingBoards()
        keepSnapshot()
    }

    /// Reads a project's board, for its sessions (MOB-116), and keeps it up
    /// from then on (MOB-208).
    func readBoard(_ project: Project.ID) async {
        if reading[project] != nil {
            reading[project] = true
            return
        }
        repeat {
            reading[project] = false
            let changes = changeCount[project]
            if let loaded = try? await connection.board(project) {
                if changeCount[project] == changes {
                    keep(loaded, for: project)
                } else {
                    // The iPad changed it meanwhile: what came may not
                    // have it yet.
                    reading[project] = true
                }
            }
        } while reading[project] == true
        reading[project] = nil
        keepSnapshot()
    }

    private func keep(_ loaded: LoadedBoard, for project: Project.ID) {
        boards[project] = loaded.board
        rails[project] = loaded.rails
        scenes[project] = loaded.scene
        boardJSON[project] = loaded.json
        for card in loaded.board.cards where card.status != .working {
            turnStarted[card.sessionId] = nil
        }
    }

    // MARK: Changing a board (MOB-220…MOB-235)

    /// Whether its board can be changed here: read, from a machine that's
    /// there (MOB-235).
    func canChange(_ project: Project.ID) -> Bool {
        !readOnly && boardJSON[project] != nil
    }

    /// The board as it would show with `edit` made, without making it:
    /// what a finger shows while it moves or resizes something.
    func preview(_ edit: BoardEdit, on project: Project.ID) -> BoardScene? {
        guard let json = boardJSON[project] else { return nil }
        return try? ChangedBoard(edit, on: json).loaded.scene
    }

    /// Makes `edit` on a project's board (MOB-228): it shows at once, then
    /// goes to its machine as the board's own calls, and Undo can take it
    /// back (MOB-233). What it made, a new note's or shape's id. It throws,
    /// in words to show, when it can't be made, or when the machine turns
    /// it down, after which the board is read again.
    @discardableResult
    func change(_ edit: BoardEdit, on project: Project.ID) async throws -> String? {
        guard canChange(project), let json = boardJSON[project] else { throw BoardChangeRefused() }
        let changed = try ChangedBoard(edit, on: json)
        guard !changed.calls.isEmpty else { return nil }
        undos[project, default: []].append(changed.undo)
        try await make(changed, on: project)
        return changed.made
    }

    /// Takes back the iPad's own last change to a project's board (MOB-233),
    /// with the calls that put things as they were.
    func undo(on project: Project.ID) async throws {
        guard canChange(project), let json = boardJSON[project], let calls = undos[project]?.popLast() else { return }
        try await make(ChangedBoard(making: calls, on: json), on: project)
    }

    private func make(_ changed: ChangedBoard, on project: Project.ID) async throws {
        changeCount[project, default: 0] += 1
        keep(changed.loaded, for: project)
        do {
            try await connection.make(changed.calls)
        } catch {
            // What its machine kept is what shows.
            await readBoard(project)
            throw error
        }
        keepSnapshot()
    }

    /// Revokes this phone's device on a server it can reach (MOB-019,
    /// MOB-020): the one `devices:list` marks `current`. One it can't
    /// reach is only forgotten.
    func revokeThisDevice() async {
        guard status.state == .connected,
            let devices = try? await connection.call("devices:list", as: [ThisDevice.Listed].self),
            let mine = devices.first(where: { $0.current == true })
        else { return }
        _ = try? await connection.call("devices:revoke", ["id": mine.id], as: NoAnswer.self)
    }

    /// Reads a session's queue (MOB-127); `queue` events keep it from then on.
    func readQueue(_ session: String) async {
        if let items = try? await connection.call(
            "session:queue", ["sessionId": session], as: [QueuedPrompt].self)
        {
            queues[session] = items
        }
    }

    /// Words typed in at Claude's prompt (CHAT-022, MOB-126): an idle
    /// Claude takes them now, a working one at its next step, and a session
    /// that isn't running resumes with them.
    func send(_ text: String, to session: String, in project: Project.ID) async throws {
        _ = try await connection.call(
            "session:send", ["projectId": project, "sessionId": session, "text": text], as: NoAnswer.self)
    }

    /// Words queued for when Claude's turn ends (CHAT-021, MOB-126).
    func enqueue(_ text: String, for session: String) async throws {
        let prompt = try await connection.call(
            "session:enqueue", ["sessionId": session, "text": text], as: QueuedPrompt.self)
        // Its `queue` event may have come first.
        if queues[session]?.contains(where: { $0.id == prompt.id }) != true {
            queues[session, default: []].append(prompt)
        }
    }

    /// A session's queue replaced (MOB-127): at once here, then on the
    /// machine, whose `queue` event says the same.
    func setQueue(_ items: [QueuedPrompt], for session: String) async throws {
        queues[session] = items
        struct Queue: Encodable {
            var sessionId: String
            var items: [QueuedPrompt]
        }
        _ = try await connection.call("session:set-queue", Queue(sessionId: session, items: items), as: NoAnswer.self)
    }

    /// A recording turned into words, by a Mac (MOB-038): `audio` is an
    /// m4a. A `projectId` of the Mac's own hints the words with its names.
    func transcribe(_ audio: Data, projectId: String?) async throws -> TranscribeResult {
        struct Recording: Encodable {
            var audio: String
            var mimeType = "audio/mp4"
            var projectId: String?
        }
        return try await connection.call(
            "voice:transcribe", Recording(audio: audio.base64EncodedString(), projectId: projectId),
            as: TranscribeResult.self)
    }

    /// A view's page as the machine serves it, its theme and bridge in it
    /// (MOB-142, MOB-194).
    func page(_ viewId: String) async throws -> PageFile {
        try await connection.download(viewId)
    }

    /// A call from a page's bridge (MOB-143): `views:call`, which a Mac or
    /// a server answers as it does for its own window's pages, `nodus.submit`
    /// among them (CHAT-031).
    func viewCall(_ method: String, args: JSONValue, view: String, in project: Project.ID) async throws -> JSONValue {
        struct ViewCall: Encodable {
            var projectId: String
            var viewId: String
            var method: String
            var args: JSONValue
        }
        return try await connection.call(
            "views:call", ViewCall(projectId: project, viewId: view, method: method, args: args), as: JSONValue.self)
    }

    /// Claude's guess, on this machine, at which of `projects` one line goes
    /// to (MOB-071).
    func guess(_ text: String, over projects: [GuessProject], defaultProjectId: String?) async throws
        -> ProjectGuess
    {
        try await connection.guess(text, over: projects, defaultProjectId: defaultProjectId)
    }

    /// Starts a session here with one line as its first prompt (MOB-164),
    /// and gives its id.
    func start(_ text: String, in project: Project.ID) async throws -> String {
        try await connection.start(text, in: project)
    }

    /// Keys to a session's terminal: Esc stops Claude (MOB-128).
    func write(_ data: String, to session: String) async throws {
        _ = try await connection.call("session:write", ["sessionId": session, "data": data], as: NoAnswer.self)
    }

    /// Joins `project`'s call here, muted (MOB-242). It throws, in the
    /// machine's words, while it isn't connected or has no calls.
    func joinCall(_ project: Project.ID) throws -> PhoneCall {
        try PhoneCall(machine: connection, project: project)
    }

    /// Stops talking to it, at once.
    func close() {
        connection.close()
    }

    /// `needs:list` (MOB-060). A machine that doesn't know it is a server
    /// from before, which shows nothing there and says so (MOB-070).
    private func refreshNeeds() async {
        do {
            needs = try await connection.call("needs:list", as: [Need].self)
            needsUnknown = false
        } catch MachineError.Call(_, let message) where NeedsCall.unknown(message) {
            needs = []
            needsUnknown = true
        } catch {
            // It went: what it said last stays (MOB-111).
        }
    }

    /// Reads the board of each listed project whose counts say something
    /// works there, and that it hasn't read (MOB-109).
    private func readWorkingBoards() async {
        let unread = listed.filter { (stats[$0.id]?.working ?? 0) > 0 && boards[$0.id] == nil }
        await withTaskGroup(of: Void.self) { group in
            for project in unread {
                group.addTask { await self.readBoard(project.id) }
            }
        }
    }

    private func refreshStats() async {
        if let counted = try? await connection.call("projects:stats", as: [String: ProjectStats].self) {
            stats = counted
        }
    }

    private func hear(_ update: MachineUpdate) {
        switch update {
        case .status(let status):
            let was = self.status.state
            self.status = status
            hello = connection.hello ?? hello
            if let hello, hello.name != saved.name || hello.kind != saved.kind {
                saved.name = hello.name
                saved.kind = hello.kind
                changed?()
            }
            if status.state == .connected, was != .connected {
                seen()
                Task { await refresh() }
            } else if was == .connected {
                // The moment it went is when it was last seen.
                seen()
            }
            if status.state != .connected {
                // Who's in its calls comes again with the next watch
                // (SRV-192); meanwhile nobody can join them.
                calls = [:]
            }
        case .event(.projectsChanged):
            Task { await refresh() }
        case .event(.status(let session, let status, let live)):
            heard(session, status, live: live)
        case .event(.queue(let session, let items)):
            queues[session] = items
        case .event(.needs(let needs)):
            self.needs = needs
            needsUnknown = false
            keepSnapshot()
        case .event(.boardChanged(let project)):
            if boards[project] != nil {
                Task { await readBoard(project) }
            }
        case .event(.presence(let project, let peers)):
            self.peers[project] = peers
        case .event(.call(let roster)):
            calls[roster.project] = roster
        case .event, .notice:
            break
        }
    }

    /// A session's status changed (MOB-208): its card's dot follows, and a
    /// turn starts or ends. One on a board it hasn't read may be where
    /// something now works, so the counts say whether to read it.
    private func heard(_ session: String, _ status: SessionStatus, live: Bool) {
        var known = false
        for (project, board) in boards {
            guard let at = board.cards.firstIndex(where: { $0.sessionId == session }) else { continue }
            known = true
            // A status event comes only when the status changes.
            if status == .working, board.cards[at].status != .working {
                turnStarted[session] = .now
            }
            boards[project]?.cards[at].status = status
            boards[project]?.cards[at].live = live
            scenes[project]?.set(status: status, live: live, of: session)
        }
        if status != .working {
            turnStarted[session] = nil
        } else if !known {
            turnStarted[session] = .now
        }
        Task {
            await refreshStats()
            if !known {
                await readWorkingBoards()
            }
        }
    }

    /// Keeps what it said last on disk, while it's the machine's own.
    private func keepSnapshot() {
        guard !fromSnapshot, let projects else { return }
        store.keep(
            Snapshot(
                hello: hello, projects: projects, stats: stats, needs: needs, boards: boards, chats: chats,
                rails: rails, scenes: scenes, savedAt: .now),
            for: id)
    }

    private func seen() {
        saved.lastSeen = .now
        changed?()
    }

    /// What to show for a failed call: the machine's own words.
    nonisolated static func why(_ error: any Error) -> String {
        switch error {
        case MachineError.Call(_, let message), MachineError.BadArguments(let message):
            message
        case BoardError.Unreadable(let message):
            message
        default:
            error.localizedDescription
        }
    }
}

/// A change on a board that can't be changed here (MOB-235).
struct BoardChangeRefused: LocalizedError {
    var errorDescription: String? { "This board can’t be changed while its machine is away." }
}

/// `needs:list` on a machine from before it (MOB-070).
enum NeedsCall {
    /// Whether a failed `needs:list` says the machine doesn't know it: a
    /// server turns down a call it doesn't know as one the app keeps to
    /// itself (SRV-025), and one that reads it says it can't.
    static func unknown(_ message: String) -> Bool {
        message == "Not available on a server" || message.contains("needs:list")
    }
}

/// An answer the app doesn't read, such as `devices:revoke`'s null.
struct NoAnswer: Decodable {
    init(from decoder: any Decoder) throws {}
}

/// How the Mac's projects grid orders projects (`sort_projects` in
/// crates/nodus-ui-base/src/state.rs): the most recently opened first, then the
/// newest. The phone leaves archived ones out.
enum ProjectOrder {
    static func listed(_ projects: [Project]) -> [Project] {
        projects
            .filter { $0.archived != true }
            .sorted { a, b in
                let opened = (b.openedAt ?? 0) - (a.openedAt ?? 0)
                return (opened != 0 ? opened : b.createdAt - a.createdAt) < 0
            }
    }

    /// `<n> working · <n> waiting` (MOB-110).
    static func counts(_ stats: ProjectStats) -> String {
        "\(stats.working) working · \(stats.waiting) waiting"
    }
}
