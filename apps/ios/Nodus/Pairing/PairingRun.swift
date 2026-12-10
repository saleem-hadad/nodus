import Foundation
import NodusKit
import Observation

/// One pairing link, redeemed with each machine it names (27 MOB-014): all
/// at once, each on its own, so one failing never stops the others
/// (MOB-015).
@MainActor @Observable
final class PairingRun: Identifiable {
    enum State: Equatable {
        case pairing
        case paired
        /// It said no, in its words: the code expired or was used, too many
        /// tries, another version.
        case refused(String)
        /// Nothing answered at its address.
        case unreachable
    }

    struct Target: Identifiable, Equatable {
        var url: String
        var name: String
        var code: String
        var mac: Bool
        var state: State
        var id: String { url }

        /// How its row reads.
        var words: String {
            switch state {
            case .pairing: "Pairing…"
            case .paired: "Paired"
            case .refused(let why): why
            case .unreachable: "Can’t reach \(name)"
            }
        }
    }

    nonisolated let id = UUID()
    private(set) var targets: [Target] = []
    /// Why the link can't be used: it isn't a pairing link, or it's from a
    /// newer Nodus (MOB-011).
    private(set) var problem: String?

    private let deviceName: String
    private let platform: DevicePlatform

    init(link: String, deviceName: String, platform: DevicePlatform) {
        self.deviceName = deviceName
        self.platform = platform
        do {
            targets = try readPairLink(link: link).map {
                Target(url: $0.url, name: $0.name, code: $0.code, mac: $0.mac, state: .pairing)
            }
            if targets.isEmpty {
                problem = "There’s nothing to pair with in this code."
            }
        } catch let error as PairError {
            problem = error.words
        } catch {
            problem = error.localizedDescription
        }
    }

    var busy: Bool {
        targets.contains { $0.state == .pairing }
    }

    /// At least one machine paired, so `Done` goes home (MOB-015).
    var anyPaired: Bool {
        targets.contains { $0.state == .paired }
    }

    /// No machine in the link answered (MOB-017): most likely Tailscale is
    /// off on this phone.
    var nothingReachable: Bool {
        !targets.isEmpty && targets.allSatisfy { $0.state == .unreachable }
    }

    /// Redeems each machine's code that's still to pair, at once, and keeps
    /// each one that pairs in `machines`.
    func run(into machines: Machines) async {
        let pending = targets.filter { $0.state == .pairing }
        let (name, platform) = (deviceName, platform)
        await withTaskGroup(of: (String, Result<Redeemed, PairError>).self) { group in
            for target in pending {
                group.addTask {
                    do {
                        let redeemed = try await redeem(
                            url: target.url, code: target.code, deviceName: name, platform: platform)
                        return (target.url, .success(redeemed))
                    } catch let error as PairError {
                        return (target.url, .failure(error))
                    } catch {
                        return (target.url, .failure(.Refused(message: error.localizedDescription)))
                    }
                }
            }
            for await (url, result) in group {
                guard let at = targets.firstIndex(where: { $0.url == url }) else { continue }
                switch result {
                case .success(let redeemed):
                    let target = targets[at]
                    let hello = redeemed.machineHello
                    await machines.pair(
                        url: target.url, name: hello?.name ?? target.name,
                        kind: hello?.kind ?? (target.mac ? .mac : .server), token: redeemed.token)
                    targets[at].state = .paired
                case .failure(let error):
                    targets[at].state = error.unreachable ? .unreachable : .refused(error.words)
                }
            }
        }
    }

    /// `Try again` (MOB-017): the machines that didn't answer, with the codes
    /// they still have.
    func tryAgain(into machines: Machines) async {
        for at in targets.indices where targets[at].state == .unreachable {
            targets[at].state = .pairing
        }
        await run(into: machines)
    }
}
