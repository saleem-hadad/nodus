import Foundation

/// A session's screen on its machine (27 MOB-144…MOB-149), read through the
/// Rust `Screen`: the session is opened as it is, so its terminal keeps its
/// size and nothing the phone types resizes it (MOB-075), and its output
/// goes into a terminal with no screen of its own. What comes out is the
/// dialog Claude shows there, its options, and the keys that pick each one.
public final class SessionScreen: Sendable {
    let screen: Screen
    /// Each change of the dialog on the screen: one came, it changed, or it
    /// went (`nil`). It ends once this is let go; iterate it in a task that
    /// is cancelled when the screen is no longer wanted.
    public let dialogs: AsyncStream<ScreenDialog?>

    public init(_ connection: MachineConnection, projectId: String, sessionId: String) {
        let (dialogs, continuation) = AsyncStream.makeStream(of: ScreenDialog?.self)
        self.dialogs = dialogs
        screen = Screen.open(
            machine: connection.machine, projectId: projectId, sessionId: sessionId,
            listener: DialogEars(continuation))
    }

    /// The dialog on the screen now, if one shows.
    public var dialog: ScreenDialog? { screen.dialog() }

    /// The screen as text, at the session's own size (MOB-147).
    public var lines: ScreenLines { screen.lines() }

    /// Picks the option with this label in the dialog as it shows now, and
    /// gives the keys sent: empty when it no longer shows that option, so
    /// nothing went (MOB-146).
    public func pick(_ label: String) async throws -> String {
        try await screen.pick(label: label)
    }

    /// Esc, while a dialog that takes it shows (MOB-146, MOB-148).
    public func cancel() async throws -> String {
        try await screen.cancel()
    }

    /// Return, while a dialog with no options read shows (MOB-148).
    public func confirm() async throws -> String {
        try await screen.confirm()
    }

    /// No more of the session's output: `session:close`, and `dialogs` ends.
    public func close() {
        screen.close()
    }
}

/// Hands each change of the dialog to the stream, from the Rust threads.
private final class DialogEars: ScreenListener {
    let continuation: AsyncStream<ScreenDialog?>.Continuation

    init(_ continuation: AsyncStream<ScreenDialog?>.Continuation) {
        self.continuation = continuation
    }

    deinit {
        continuation.finish()
    }

    func dialog(dialog: ScreenDialog?) {
        continuation.yield(dialog)
    }
}
