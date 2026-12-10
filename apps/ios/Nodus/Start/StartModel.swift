import Foundation
import NodusKit
import Observation
import SwiftUI

/// One line to start something (27 MOB-160…MOB-166): the words, the project
/// they'll start in, and Claude's guess at it. It lives as long as the app,
/// so words left in a sheet that was closed are there when it opens again,
/// until they're sent (MOB-166).
@MainActor @Observable
final class StartModel {
    var text = ""
    var selection: TextSelection?
    /// Where Send starts it: the chip's project.
    private(set) var project: ProjectRef?
    /// Claude's reason for the chip's project, when it guessed it (MOB-161).
    private(set) var why: String?
    /// A guess is under way.
    private(set) var guessing = false
    /// The project was picked by hand, so nothing guesses any more.
    private(set) var picked = false
    private(set) var sending = false
    /// Why the last Send didn't start it, in the machine's words (MOB-165).
    private(set) var problem: String?

    @ObservationIgnored private var guess: Task<Void, Never>?
    @ObservationIgnored private let defaults: UserDefaults

    /// How long the words must stay as they are before a guess (MOB-161).
    static let quiet = Duration.seconds(1)
    private static let lastKey = "startedIn"

    init(defaults: UserDefaults = .standard, arguments: [String] = ProcessInfo.processInfo.arguments) {
        self.defaults = defaults
        if DevFlags.forgetMachines(arguments: arguments) {
            defaults.removeObject(forKey: Self.lastKey)
        }
    }

    /// The sheet opened: the chip shows a project, the one last started in
    /// when it's still there (MOB-161).
    func opened(_ machines: Machines) {
        problem = nil
        listed(machines)
    }

    /// The projects changed: a chip with no project, or one that's gone,
    /// takes one.
    func listed(_ machines: Machines) {
        if let project, machines.project(project) != nil {
            return
        }
        project = last(machines) ?? Self.first(machines)
        why = nil
    }

    /// The words changed: once they've stayed so for a second, the phone
    /// asks for a guess, unless a project was picked (MOB-161).
    func edited(_ machines: Machines) {
        problem = nil
        guess?.cancel()
        guard !picked else { return }
        let asked = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !asked.isEmpty else {
            guessing = false
            return
        }
        guess = Task { [weak self] in
            try? await Task.sleep(for: Self.quiet)
            guard !Task.isCancelled else { return }
            await self?.ask(asked, machines)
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

    /// A project picked by hand (MOB-163): it stays, with no more guesses.
    func pick(_ ref: ProjectRef) {
        guess?.cancel()
        guessing = false
        picked = true
        project = ref
        why = nil
        problem = nil
    }

    /// Starts a session with the words in the chip's project (MOB-164) and
    /// gives its chat, with the new card read. When it can't, the words
    /// stay, with the machine's reason (MOB-165).
    func send(_ machines: Machines) async -> ChatRef? {
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !words.isEmpty, !sending, let project, let machine = machines.machine(project.machine) else {
            return nil
        }
        guess?.cancel()
        guessing = false
        sending = true
        problem = nil
        defer { sending = false }
        do {
            let session = try await machine.start(words, in: project.project)
            defaults.set([project.machine, project.project], forKey: Self.lastKey)
            text = ""
            selection = nil
            why = nil
            picked = false
            // The new card, for the chat's title.
            await machine.readBoard(project.project)
            return ChatRef(machine: machine.id, project: project.project, session: session)
        } catch {
            problem = MachineModel.why(error)
            return nil
        }
    }

    /// The words and the chip's project can go: a machine that can be
    /// reached has it.
    func ready(_ machines: Machines) -> Bool {
        guard let project, let machine = machines.machine(project.machine) else { return false }
        return !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !sending && !machine.readOnly
    }

    /// Asks the machine that guesses (MOB-162) over every project the phone
    /// can start in: the paired Mac when it can be reached, else the first
    /// server that answers. With no answer, the chip keeps its project.
    private func ask(_ asked: String, _ machines: Machines) async {
        let reachable = machines.all.filter { !$0.readOnly }
        let projects = reachable.flatMap { machine in
            machine.listed.map { GuessProject(id: $0.id, name: $0.name, machine: machine.name) }
        }
        guard !projects.isEmpty else { return }
        let guessers = reachable.filter { $0.kind == .mac } + reachable.filter { $0.kind == .server }
        guessing = true
        defer { guessing = false }
        for guesser in guessers {
            guard let answer = try? await guesser.guess(asked, over: projects, defaultProjectId: project?.project)
            else { continue }
            // Words changed, or a project was picked, while it guessed.
            guard !Task.isCancelled, !picked, text.trimmingCharacters(in: .whitespacesAndNewlines) == asked else {
                return
            }
            if let id = answer.projectId,
                let machine = reachable.first(where: { $0.listed.contains { $0.id == id } })
            {
                project = ProjectRef(machine: machine.id, project: id)
                why = answer.why.isEmpty ? nil : answer.why
            }
            return
        }
    }

    /// The project last started in, while a machine still lists it.
    private func last(_ machines: Machines) -> ProjectRef? {
        guard let saved = defaults.stringArray(forKey: Self.lastKey), saved.count == 2 else { return nil }
        let ref = ProjectRef(machine: saved[0], project: saved[1])
        return machines.project(ref) != nil ? ref : nil
    }

    /// The first project listed on a machine that can be reached, else on
    /// any machine.
    private static func first(_ machines: Machines) -> ProjectRef? {
        let ordered = machines.all.filter { !$0.readOnly } + machines.all.filter(\.readOnly)
        for machine in ordered {
            if let project = machine.listed.first {
                return ProjectRef(machine: machine.id, project: project.id)
            }
        }
        return nil
    }
}

extension Machines {
    /// A project the phone lists, with its machine.
    func project(_ ref: ProjectRef) -> (MachineModel, Project)? {
        guard let machine = machine(ref.machine), let project = machine.listed.first(where: { $0.id == ref.project })
        else { return nil }
        return (machine, project)
    }
}
