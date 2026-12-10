import SwiftUI

/// Nodus on iPhone and iPad (spec 27): one app for both, following the
/// system's light or dark appearance (MOB-100).
@main
struct NodusApp: App {
    @State private var machines = Machines(dev: DevMachine(arguments: ProcessInfo.processInfo.arguments))
    private let appearance = DevAppearance.from(arguments: ProcessInfo.processInfo.arguments)

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(machines)
                .preferredColorScheme(appearance)
        }
    }
}
