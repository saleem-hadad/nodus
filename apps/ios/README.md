# Nodus for iPhone and iPad

The app of spec 27 (`docs/specs/27-mobile.md`), built slice by slice from `docs/specs/27-mobile-plan.md`.

- `Nodus.xcodeproj`: the app (`Nodus`), `NodusTests` and `NodusUITests`. Its groups follow their folders, so a new file needs no change to the project.
- `NodusKit/`: the Swift package over the Rust core (`crates/nodus-mobile`), with Codable models for the machines' JSON.
- `Fixtures/`: what the fake machine answers, written by `crates/nodus-mobile/tests/fixtures.rs`.
- `scripts/build-rust.sh`: the Rust core as `NodusKit/NodusCore.xcframework`, its Swift bindings, and the fake machine.
- `scripts/fake-machine.sh`: starts and stops the fake machine for the UI tests.
- `AppIcon.svg`: the app's icon, the Mac's full bleed and opaque, as the App Store wants it. `scripts/app-icon.sh` draws it into `Nodus/Assets.xcassets`.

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

`-NodusAppearance light|dark` sets its look over the system's, and `-NodusForgetMachines` forgets every paired machine, token and snapshot first. `-NodusDevMachine` can come more than once, for a Mac and a server at once.

The fake machine's fixtures have states in `Fixtures/states/`: `none` (nothing needs you), `many` (more than a screen holds) and `box` (a server of its own). `--state many` answers from one, `--live-times` moves the fixtures' times to now, and `curl -X POST <url>/fake/state?name=none` changes the state while the app watches.

To pair with the fake machine as a phone pairs with a Mac (MOB-010…), give the app a link with a fresh code:

```sh
apps/ios/scripts/fake-machine.sh start
xcrun simctl openurl booted "$(apps/ios/scripts/fake-machine.sh link)"
```

The first time on a simulator, iOS asks `Open in “Nodus”?` (the UI tests answer it). Paste Link in the app takes the same link as text. How to pair a real phone, and what Tailscale needs, is in [docs/mobile.md](../../docs/mobile.md).

`scripts/live-pair.py <simulator> [light|dark]` pairs the app with the real Mac app, driven through its `NODUS_AUTOMATION` harness, and a dev `nodus-server`: the QR in Settings → Phones is read off a screenshot and opened with `simctl openurl`. It needs `cargo build -p nodus -p nodus-server` and the app installed on the simulator first, and leaves screenshots in `target/nodus-mobile/live`.

## Testing

```sh
xcodebuild test -project apps/ios/Nodus.xcodeproj -scheme Nodus -destination 'platform=iOS Simulator,name=iPhone 18 Pro'
swift test --package-path apps/ios/NodusKit
```

The scheme's test action starts the fake machine and stops it after. The UI tests' screenshots go to `target/nodus-mobile/screenshots`. CI runs both on a simulator when the app or its Rust core changes (`.github/workflows/ios.yml`).

## TestFlight

`.github/workflows/ios-testflight.yml` archives the app and uploads it to App Store Connect (MOB-199). Start it by hand from Actions › TestFlight › Run workflow, or with `gh workflow run ios-testflight.yml`. Each run's build number is the run's own number. Apple processes the build before it shows in TestFlight, which takes minutes to an hour.

The archive isn't signed. The upload signs it for the team the Mac app is signed with (`APPLE_TEAM_ID`), with an App Store Connect API key, and Xcode makes the distribution certificate and the App Store profile itself. So it needs these, once:

1. **The App ID.** In [Certificates, Identifiers & Profiles](https://developer.apple.com/account/resources/identifiers/list), on that team: Identifiers › + › App IDs › App, an explicit bundle ID `dev.saleem.nodus.ios`, described as `Nodus`, with no capabilities.
2. **The app record.** In [App Store Connect](https://appstoreconnect.apple.com/apps): Apps › + › New App. Platform iOS, any name that's free on the App Store (it can change later), bundle ID `dev.saleem.nodus.ios`, SKU `nodus-ios`.
3. **An API key.** App Store Connect › Users and Access › Integrations › App Store Connect API › Team Keys › +, with **Admin** access, which making the cloud-managed distribution certificate needs. Download its `.p8` file (it downloads only once), and note its Key ID and the Issuer ID above the list.
4. **The secrets.** `APPLE_TEAM_ID` is set already, for the Mac app's releases. The other three:

   ```sh
   gh secret set ASC_KEY_ID          # the Key ID
   gh secret set ASC_ISSUER_ID       # the Issuer ID
   gh secret set ASC_KEY_P8 < AuthKey_XXXXXXXXXX.p8
   ```

A run without them stops at its first step and names the ones that are missing.

App Store Connect asks about the app's encryption (Export Compliance) for each build before testers get it, until `ITSAppUsesNonExemptEncryption` is in the app's Info.plist.
