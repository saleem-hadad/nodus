import NodusKit
import Observation
import UIKit

/// The phone's board call (27 MOB-240…MOB-252): one at a time, across every
/// machine. Join asks for the microphone the first time (MOB-252), joins on
/// the board's server, muted, through the Rust `CallLink`, and starts the
/// phone's audio beside it (MOB-244). The bar draws what it holds: the
/// call, and why the last one ended or couldn't start.
@MainActor @Observable
final class Calls {
    /// The app's one.
    static let app = Calls()

    /// The call the phone is in, or joining.
    struct Current {
        let machine: MachineModel.ID
        let project: Project
        var state: CallState
        let call: PhoneCall

        /// The roster's person who's this phone: its slot's, once in.
        func isMe(_ person: CallPerson) -> Bool {
            state.slot == person.slot
        }

        /// Someone's level, 0–1: this phone's own for its slot.
        func level(of person: CallPerson) -> Float {
            if isMe(person) {
                return state.me
            }
            return state.levels.first { $0.slot == person.slot }?.level ?? 0
        }
    }

    /// Why a call ended without Leave, or couldn't start, in words to show
    /// under its project's bar (MOB-242, MOB-243), until Join is tapped
    /// again.
    struct Problem: Equatable {
        let machine: MachineModel.ID
        let project: String
        let text: String
    }

    private(set) var current: Current?
    private(set) var problem: Problem?
    /// The microphone isn't allowed: the call only plays, and stays muted
    /// (MOB-252).
    private(set) var microphoneRefused = false

    @ObservationIgnored private var device: (any CallDevice)?
    @ObservationIgnored private var listening: Task<Void, Never>?
    @ObservationIgnored private let canned: DevFlags.CannedCall?

    /// MOB-252's words.
    static let allowMicrophone = "Allow the microphone for Nodus in Settings."

    init(canned: DevFlags.CannedCall? = DevFlags.cannedCall(arguments: ProcessInfo.processInfo.arguments)) {
        self.canned = canned
    }

    /// Whether `machine`'s boards have a call: a server's whose hello says
    /// so (MOB-240). A Mac's never do (MOB-042).
    static func has(_ machine: MachineModel) -> Bool {
        machine.kind == .server && machine.hello?.calls == true
    }

    /// Whether the phone is in, or joining, `project`'s call on `machine`.
    func isIn(_ project: Project.ID, on machine: MachineModel) -> Bool {
        current.map { $0.project.id == project && $0.machine == machine.id } ?? false
    }

    /// The problem to show under `project`'s bar, if it's that one's.
    func problem(for project: Project.ID, on machine: MachineModel) -> String? {
        problem.flatMap { $0.project == project && $0.machine == machine.id ? $0.text : nil }
    }

    /// Joins `project`'s call on `machine`, muted (MOB-242), out of any
    /// other first. The phone's audio starts with it: without the
    /// microphone it only plays (MOB-252).
    func join(_ project: Project, on machine: MachineModel) async {
        guard !isIn(project.id, on: machine) else { return }
        leave()
        problem = nil
        let device: any CallDevice = canned.map { CannedDevice(allowed: $0 != .denied) } ?? EngineDevice()
        let allowed = await device.allowed()
        let call: PhoneCall
        do {
            call = try machine.joinCall(project.id)
        } catch {
            problem = Problem(machine: machine.id, project: project.id, text: MachineModel.why(error))
            return
        }
        do {
            try device.start(call, microphone: allowed)
        } catch {
            call.leave()
            problem = Problem(
                machine: machine.id, project: project.id,
                text: "The call’s sound didn’t start: \(error.localizedDescription)")
            return
        }
        microphoneRefused = !allowed
        self.device = device
        current = Current(machine: machine.id, project: project, state: call.link.state(), call: call)
        listening = Task { [weak self] in
            for await update in call.updates {
                self?.hear(update, from: call)
            }
        }
    }

    /// Mutes or unmutes what the phone sends (MOB-246). Without the
    /// microphone it stays muted.
    func setMuted(_ muted: Bool) {
        guard let current, muted || !microphoneRefused else { return }
        current.call.setMuted(muted)
    }

    /// Out of the call, at once (MOB-246).
    func leave() {
        guard let current else { return }
        current.call.leave()
        stop()
    }

    /// A voice prompt started or stopped recording (MOB-248): while it
    /// records, the call sends nothing, and the others see it.
    func prompting(_ on: Bool) {
        current?.call.setPrompting(on)
    }

    /// The call's sound is on: a voice prompt then records beside it, in
    /// its audio session, rather than taking the session over.
    var soundOn: Bool {
        device != nil
    }

    private func hear(_ update: CallUpdate, from call: PhoneCall) {
        guard let current, current.call === call else { return }
        switch update {
        case .changed(let state):
            self.current?.state = state
        case .ended(let message):
            if let message {
                problem = Problem(machine: current.machine, project: current.project.id, text: message)
            }
            stop()
        }
    }

    private func stop() {
        device?.stop()
        device = nil
        listening?.cancel()
        listening = nil
        current = nil
        microphoneRefused = false
    }
}
