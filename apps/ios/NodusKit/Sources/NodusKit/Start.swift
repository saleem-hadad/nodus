import Foundation

/// A project a machine guesses over (27 MOB-071), from any of the phone's
/// machines: `machine` is its machine's name.
public struct GuessProject: Codable, Hashable, Sendable {
    public var id: String
    public var name: String
    public var machine: String

    public init(id: String, name: String, machine: String) {
        self.id = id
        self.name = name
        self.machine = machine
    }
}

/// A machine's guess at where one line goes (MOB-071, MOB-073): no project
/// when Claude couldn't say, and why.
public struct ProjectGuess: Codable, Hashable, Sendable {
    public var projectId: String?
    public var why: String

    public init(projectId: String?, why: String) {
        self.projectId = projectId
        self.why = why
    }
}

extension MachineConnection {
    /// Claude's guess on this machine at which of `projects`, from every
    /// machine, `text` goes to (MOB-071): `defaultProjectId` unless the
    /// line says otherwise.
    public func guess(_ text: String, over projects: [GuessProject], defaultProjectId: String?) async throws
        -> ProjectGuess
    {
        struct Asked: Encodable {
            var text: String
            var projects: [GuessProject]
            var defaultProjectId: String?
        }
        return try await call(
            "capture:guess", Asked(text: text, projects: projects, defaultProjectId: defaultProjectId),
            as: ProjectGuess.self)
    }

    /// Starts a session in `projectId` on this machine with `text` as its
    /// first prompt, where floating capture would put its card (MOB-164),
    /// and gives its id. It throws a `MachineError` in the machine's words,
    /// and then nothing was made (MOB-165).
    public func start(_ text: String, in projectId: String) async throws -> String {
        try await machine.start(projectId: projectId, text: text)
    }
}
