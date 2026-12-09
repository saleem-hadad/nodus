# Nodus for iPhone and iPad

The app of spec 27 (`docs/specs/27-mobile.md`), built slice by slice from `docs/specs/27-mobile-plan.md`.

- `Nodus.xcodeproj`: the app (`Nodus`), `NodusTests` and `NodusUITests`. Its groups follow their folders, so a new file needs no change to the project.
- `NodusKit/`: the Swift package over the Rust core (`crates/nodus-mobile`), with Codable models for the machines' JSON.
- `Fixtures/`: what the fake machine answers, written by `crates/nodus-mobile/tests/fixtures.rs`.
- `scripts/build-rust.sh`: the Rust core as `NodusKit/NodusCore.xcframework`, its Swift bindings, and the fake machine.
- `scripts/fake-machine.sh`: starts and stops the fake machine for the UI tests.

## Building

Run the Rust build once after a checkout, since Xcode needs the framework before it can open NodusKit:

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
apps/ios/scripts/build-rust.sh --debug
```

From then on, the scheme runs it before every build, and it's near instant when nothing changed. If it fails, the build fails with cargo's errors, which also go to `target/nodus-mobile/pre-build.log`.

## Running against a machine

A debug build connects to the machine its launch arguments name, with no pairing:

```sh
cargo run -p nodus-mobile --example fake-machine -- --fixtures apps/ios/Fixtures
xcrun simctl launch booted dev.saleem.nodus.ios -NodusDevMachine http://127.0.0.1:7420 -NodusDevToken dev
```

`-NodusAppearance light|dark` sets its look over the system's.

## Testing

```sh
xcodebuild test -project apps/ios/Nodus.xcodeproj -scheme Nodus -destination 'platform=iOS Simulator,name=iPhone 18 Pro'
swift test --package-path apps/ios/NodusKit
```

The scheme's test action starts the fake machine and stops it after. The UI tests' screenshots go to `target/nodus-mobile/screenshots`. CI runs both on a simulator when the app or its Rust core changes (`.github/workflows/ios.yml`).
