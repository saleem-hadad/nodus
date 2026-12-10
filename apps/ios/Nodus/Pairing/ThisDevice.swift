import NodusKit
import UIKit

/// This phone, as a machine's Devices lists it (27 MOB-014, MOB-025).
enum ThisDevice {
    /// The name iOS gives the app: the model's (`iPhone`, `iPad`), unless
    /// the app may read the one its owner gave it.
    @MainActor static var name: String {
        UIDevice.current.name
    }

    @MainActor static var platform: DevicePlatform {
        UIDevice.current.userInterfaceIdiom == .pad ? .ipad : .iphone
    }

    /// A device in `devices:list`, as far as Remove reads it: the one
    /// asking is `current` (MOB-019).
    struct Listed: Decodable {
        var id: String
        var current: Bool?
    }
}
