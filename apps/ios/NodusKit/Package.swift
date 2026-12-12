// swift-tools-version: 6.0
// NodusKit: the iOS app's Swift side of its Rust core (27 MOB-192). It wraps
// the UniFFI bindings of crates/nodus-mobile and holds Codable models for the
// domain's JSON. The framework and the bindings are made by
// ../scripts/build-rust.sh, so run it before building or testing.
import PackageDescription

let package = Package(
    name: "NodusKit",
    platforms: [.iOS(.v18), .macOS(.v15)],
    products: [
        .library(name: "NodusKit", targets: ["NodusKit"]),
    ],
    targets: [
        // crates/nodus-mobile as a static library for the phone, the
        // simulator and the Mac that runs `swift test`. Git-ignored, as are
        // its bindings in Sources/NodusKit/Generated.
        .binaryTarget(name: "NodusCore", path: "NodusCore.xcframework"),
        .target(
            name: "NodusKit", dependencies: ["NodusCore"],
            // On the Mac, the chat's nodus-transcripts brings nodus-platform's
            // Mac code into the macOS slice, and the call's nodus-voice its
            // voice unit's, which need their frameworks.
            linkerSettings: [
                "AppKit", "ApplicationServices", "AudioToolbox", "AVFoundation", "CoreAudio", "CoreGraphics",
                "UserNotifications",
            ]
            .map { .linkedFramework($0, .when(platforms: [.macOS])) }),
        // Decodes apps/ios/Fixtures, and talks to the fake machine on the Mac.
        .testTarget(name: "NodusKitTests", dependencies: ["NodusKit"]),
    ]
)
