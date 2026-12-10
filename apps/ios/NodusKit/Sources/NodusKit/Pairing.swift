import Foundation

// Pairing (27 MOB-010…MOB-020) goes through the Rust core: `readPairLink`
// reads the link the Mac's QR holds, the same `PairLink` the Mac writes, and
// `redeem` asks a machine's hello, then redeems its code for a token of the
// phone's own. These read their answers in Swift's terms.

extension Redeemed {
    /// The hello the machine answered before the code went: its name, kind
    /// and features.
    public var machineHello: Hello? {
        try? Wire.decode(Hello.self, from: hello)
    }
}

extension PairError {
    /// What to show, in the machine's words where it gave some.
    public var words: String {
        switch self {
        case .Link(let message), .Unreachable(let message), .Refused(let message):
            message
        }
    }

    /// Nothing answered at its address: off, asleep, or no Tailscale.
    public var unreachable: Bool {
        if case .Unreachable = self { true } else { false }
    }
}
