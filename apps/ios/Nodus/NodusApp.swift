import SwiftUI

/// Nodus on iPhone and iPad (spec 27): one app for both, following the
/// system's light or dark appearance (MOB-100).
@main
struct NodusApp: App {
    @State private var machines: Machines
    @State private var pairing = Pairing()
    private let appearance: ColorScheme?

    init() {
        let arguments = ProcessInfo.processInfo.arguments
        if DevFlags.forgetMachines(arguments: arguments) {
            MachineStore.app.forgetEverything()
        }
        _machines = State(initialValue: Machines(dev: DevMachine.all(arguments: arguments)))
        appearance = DevAppearance.from(arguments: arguments)
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(machines)
                .environment(pairing)
                .environment(Calls.app)
                .preferredColorScheme(appearance)
                // The system Camera, or a link, opens the app with the
                // pairing link (MOB-013).
                .onOpenURL { url in
                    pairing.sheet = .link(url.absoluteString)
                }
        }
    }
}
