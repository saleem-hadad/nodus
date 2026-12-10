# Nodus on iPhone and iPad: plan

Ticket T-184. Spec: `docs/specs/27-mobile.md` (IDs `MOB-`), written by slice S1.

This plan is the source of truth for building the app. The spec says **what** the app does. The plan says **how**, and **in what order**. Slice S1 commits this file to the repo as `docs/specs/27-mobile-plan.md`, and every later slice reads it from its own worktree.

## How to work from this plan

Every slice is one ticket, one session and one pull request. Every step in a slice has a check you can run. If a session stops partway, the next one picks up from the plan and from git:

1. Read your slice below, and the spec IDs it names in `docs/specs/27-mobile.md`.
2. Run `git log --oneline origin/main..HEAD`. A commit named `S<n>.<m> …` is a step that's already done. Run the last done step's check again. If it passes, carry on from the next step. If it fails, fix that step first.
3. Commit after every step, with the message `S<n>.<m> <step title>`, and only once its check passes.
4. If the code shows the plan is wrong, change the plan in your own pull request. Add a line to **Changes to this plan** at the end, saying what changed and why. Don't drift from the plan without saying so.
5. Your pull request says which spec IDs it covers, and shows each check's output. For a UI step, it shows the screenshots.

General rules for every slice:

- **Driving the Mac app.** Use only the repo's automation harness: the `NODUS_AUTOMATION` driver and `crates/nodus-ui/parity/e2e.py`. Never run a built `nodus` binary outside it, not even `--version`. A bare binary opens your real userData and your real servers.
- **Disk.** Every worktree builds its own `target/`. Build with `CARGO_INCREMENTAL=0`, and for iOS build only `nodus-mobile`.
- **Simulators.** iOS 27.2 and iOS 18.5 are installed. `xcrun simctl list devices available` gives the device names. Take screenshots with `xcrun simctl io booted screenshot <file>`.
- **Test data.** Use the fake machine from S5 (canned answers, events and chats on `127.0.0.1:7420`, token `dev`), or `nodus-server serve --dev-token`, which only takes loopback (SRV-041).

## Goal

From an iPhone or an iPad, you can see what needs you across all your boards, read a session and answer it, talk to Claude, and start something in one line. On iPad you also see and change the board, including with Pencil. You can also join the board's call. It works the same for a project on a Nodus server and for a project on your Mac.

## Decisions (T-184 ideation, 2026-12-09)

| Question | Decision |
|---|---|
| First version | One universal app. The remote comes first on both devices (on iPad, the list and the chat sit side by side). The board comes next. |
| In it | What needs you, read a session and reply, answer Claude, talk to Claude, one line to start something, rails at a glance, see the board, change the board on iPad (with fingers and with Pencil), join the board's call. Previews aren't in it. |
| Projects on the Mac | **The Mac answers too.** The Mac app listens on its Tailscale address and speaks the same protocol as a server. One QR scan pairs the phone with the Mac and with every server the Mac is signed in to. |
| Notifications | **None in this plan.** What needs you shows a count while the app is open. Push gets its own idea later. |
| How it's built | **SwiftUI on the Mac app's own Rust client code** (`nodus-wire`, `nodus-remote`, `nodus-transcripts`, `nodus-terminal`) through UniFFI. |
| The board | **Native SwiftUI**, drawn from the board data the machine sends. Views and pages show in a web view. Ink uses PencilKit. |
| The plan | Committed to the repo next to the spec. |

Facts this rests on (checked 2026-12-09):

- `nodus-server` answers every call by calling the same core (`nodus_core::Nodus`) that the Mac app runs (`crates/nodus-server/src/dispatch.rs`). So the Mac can run the server's socket and dispatch code around its own core.
- The client crates are plain Rust on tokio, with no GPUI. `nodus-wire` (frames, client, proof SRV-030, call socket), `nodus-remote` (connecting and reconnecting), `nodus-transcripts` (turns transcript JSONL into `nodus_domain::ChatEntry` rows), and `nodus-terminal` (alacritty_terminal, for reading a screen).
- Claude's dialogs (permission asks, questions, pickers) live only in the terminal. The Mac spots them on the screen (CHAT-033, in `crates/nodus-ui/src/chat/view.rs`) and docks the terminal.
- Voice prompts and floating capture are the app's own: `voice:transcribe` and `capture:submit` aren't on the wire, and no server answers them (SRV-025; `nodus-wire`'s call list leaves them out on purpose). The Mac transcribes with its own key (VOICE-011), and a server has none.
- Floating capture starts something in a server project with that server's own calls: `session:create`, with the words as its first prompt (CAP-126, CAP-179). The project guess runs only on the Mac (spec 07, T-180).
- `session:open` takes `cols` and `rows`, and can't keep the terminal's size as it is.
- Servers listen only on Tailscale or loopback, over plain HTTP plus one WebSocket on port 7420. Calls use `/api/call`, with Opus over UDP and a TCP fallback.

## What the first version does, screen by screen

### iPhone

1. **Pair** (first run, MOB-010…). "Scan the code in Nodus on your Mac: Settings → Phones". The QR holds a `nodus://pair#…` link, so the system Camera opens the app too. One scan pairs the phone with the Mac and with each server the Mac is signed in to. If nothing can be reached, it says "Turn on Tailscale on this phone", with a button that opens Tailscale.
2. **What needs you** (home, MOB-100…). One list across all your machines:
   - Claude waiting on you: a permission ask, a question or a picker.
   - A form or page Claude put up that you haven't answered.
   - A ticket that needs you.
   - A view whose Claude needs you.

   Each row shows the project, the card's title, the reason and how long it's waited. Under the list: what's working now, then the projects grouped by machine with their working and waiting counts. A machine that's away shows "Asleep · last seen 14:02", and its projects open read-only from the last snapshot. Tapping **+** (top right) starts something in one line.
3. **Project.** Three tabs: Sessions (cards with status dots), Rails and Board.
4. **Session** (MOB-120…). The chat as on the Mac: your bubbles, Claude's words in Markdown, tool-call cards, notices and error rows with Continue. The composer has a mic. The queue sits above it, with Send now, Edit and Remove. A stop button shows while Claude works.
5. **Answering Claude** (MOB-140…).
   - Forms are native controls in the chat.
   - Charts, stats and tables are native (Swift Charts).
   - A page card opens full screen in a web view, where `nodus.submit` works.
   - A dialog opens a "Claude needs you" sheet. It shows the question from the terminal screen, with its options as buttons and a read-only "Show terminal" behind them.
6. **One line** (MOB-160…). A field and a mic. A chip shows "Starts in ‹project› · change", guessed on a machine. Send starts it, then opens the new card's chat.
7. **Rails** (MOB-180…). Each rail shows its name and counts, then its tickets in needs order with their status. Tapping a ticket opens its session. A ticket that needs you has Retry and Mark done.
8. **Board** (MOB-200…). A native canvas you can pan and zoom, read-only on iPhone. It draws:
   - cards (status, title, last line), notes, shapes, links, frames, rails as lanes, pictures and ink;
   - views as tiles that open their page full screen;
   - others' presence.

   Tapping a card opens its chat.
9. **Call** (MOB-240…). When a board's call is on, a call bar shows: Join, Mute, Leave and who's in. It keeps going while the phone is locked.

### iPad

It's the same app. `NavigationSplitView` shows the machines and projects with What needs you, then the list, then the chat. The board fills the detail area, and on iPad you can change it (MOB-220…). **Everything works with a finger; Pencil is an extra, never a requirement:**

- **With a finger:** tap to select, drag to move, drag a handle to resize, pinch and two-finger drag to zoom and pan. Long-press opens a menu (Delete, Link from here, Open). Add notes and shapes from a small toolbar, and drag from a thing's edge dot to draw a link.
- **Ink with a finger:** pick the pen in the toolbar, and one finger draws while two fingers still pan and zoom. Pick the pointer again to go back.
- **With Pencil:** Pencil always draws ink, with no tool to pick, while fingers keep moving things and the board. Pencil double-tap or squeeze toggles the eraser.
- Undo the iPad's own last change.

### Mac app

- **Settings → Phones** (MOB-050…).
  - **Pair a phone** shows the QR, with "Scan it with your phone's camera. It pairs with this Mac and your N servers."
  - The paired phones are listed with when each was last seen, and Remove.
  - The listener runs only while at least one phone is paired, or the QR is up.
  - If Tailscale isn't running on the Mac, it says "Tailscale isn't running on this Mac. Your phone can still reach your servers."
- A **What's new** slide.

## Protocol additions

All of these get `MOB-` IDs in spec 27. The ranges are a guide for S1.

### Pairing (MOB-010…029)

- **The pairing link.** `nodus://pair#<base64url JSON>`, where the JSON is `{ v: 1, mac: { url, name, code }, servers: [{ url, name, code }] }`. The codes sit in the fragment so they stay out of logs. Each code is single-use and dies after 10 minutes.
- **Server:**
  - `POST /api/pair/code`, with a device token, makes a code bound to that member: `{ code, expiresAt }`.
  - `POST /api/pair/redeem { code, deviceName, platform }` gives the new device its own token. That device is listed and revoked like any other (`devices:list`, `devices:revoke`), with its platform.
  - Redeem tries are limited like the setup claim's (SRV-060), and both routes write to the audit log.
  - `hello` lists the `pairing` feature.
- **Mac:** the same two routes on the Mac's listener, for the Mac's own codes.
- **Before sending a token,** the phone makes the machine prove it keeps the token's hash (SRV-030), as the Mac app does.
- **Tokens** go in the iOS Keychain, with `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`.

### The Mac's listener (MOB-030…049)

- The Mac app runs the server's listener (S2) around its own core. It listens on the Mac's Tailscale address, port **7421** (servers keep 7420), and only while a phone is paired or the pairing QR is up, since the first phone redeems its code there.
- It takes only the tokens of paired devices, kept as their SHA-256, as a server keeps them. Before a token gets in, it also checks with Tailscale's whois that the peer belongs to the same Tailscale user as the Mac.
- The Host check is SRV-021's.
- It answers the board, session, rails, views, git and capture calls for the Mac's **own** projects. It also answers `voice:transcribe`, which no server does: the Mac transcribes with its own key for the phone, whichever machine the words are for. It turns down the calls only a server answers (`accounts:*`, `members:*`, `setup:*`, `github:*`, `server:*`, `updates:*`), and the Mac's server projects (the phone reaches those servers directly).
- `hello` says `kind: "mac"`, with the Mac's name.
- Changes from the phone don't join the Mac's ⌘Z, just as a server member's don't.

### New calls, answered by servers and by the Mac (MOB-060…079)

- `needs:list {}` → `[{ kind, projectId, projectName, sessionId?, ticketId?, viewId?, title, since }]`. `kind` is one of `waiting`, `form`, `ticket`, `view`. An `ev:needs` event comes whenever the list changes. The core works it out from:
  - session status `waiting`;
  - `ask` and `show_page` calls that haven't been answered yet (the board's MCP tools are the core's);
  - tickets that are `needsYou`;
  - views that are `needsYou`.
- `capture:guess { text, projects: [{ id, name, machine }] }` → `{ projectId?, why }`. It runs spec 07's guess on that machine, over a list the phone sends.
- **The phone never resizes a session's terminal.** It opens sessions at the size the session already has (`ev:pty-size`), and always sends that size, so typing an option key never reflows anyone's terminal (SRV-144). `session:open` can't say "take the current size" today, so S14 adds that.

## How it's built

- **`crates/nodus-mobile`** (new) is a UniFFI library (`staticlib`) that wraps the client crates.
  - `Machine`: connect with proof, reconnect, `call(name, argsJson) -> json`, and a listener for events and presence.
  - `ChatReader`: `session:chat` chunks go through `nodus-transcripts` and come out as `ChatEntry` JSON.
  - `Screen`: a terminal stream goes into a headless `nodus-terminal`, and out come the dialog, its options and the keys to send.
  - `CallLink`: Opus and the call socket. Audio itself stays in Swift.
- **`apps/ios/scripts/build-rust.sh`** (new) builds it for `aarch64-apple-ios` and `aarch64-apple-ios-sim`, makes `NodusCore.xcframework`, and runs `uniffi-bindgen` for the Swift bindings. Both outputs are git-ignored.
- **`apps/ios/NodusKit`** (new Swift package) wraps the bindings, and holds Codable models for the domain JSON.
  - A Rust test writes JSON fixtures from real `nodus_domain` values into `apps/ios/NodusKit/Tests/Fixtures/`.
  - Swift tests decode them, so any drift between the two shows up as a failing test.
- **`apps/ios/Nodus.xcodeproj`** (new) uses folder-synchronized groups, so adding files never touches the project file. It has three targets:
  - `Nodus`: the app, iOS 18+, iPhone and iPad, bundle `dev.saleem.nodus.ios`.
  - `NodusTests`.
  - `NodusUITests`: flows and screenshots against the fake machine.
- **Web content:**
  - Pages and pictures load through a `WKURLSchemeHandler` (`nodus-page://`), backed by the Rust client.
  - The Rust sockets don't go through App Transport Security, so the app needs no `NSAllowsArbitraryLoads`.
- **Look.** The board's theme tokens (`crates/nodus-views/src/page/theme.css`, `crates/nodus-ui/src/theme/tokens.rs`) become SwiftUI colours for light and dark. Colour appears only where it means something.

## Risks

1. **Rust on iOS.** `nodus-transcripts` pulls in `notify` and `nodus-platform`, which may not build for iOS. S5 finds out first, and puts file watching behind a feature.
2. **Tailscale on the phone is required.** `autogroup:self` already lets a member's phone reach their own Mac, but calls need `udp:7420` to servers. S9 adds this to `docs/mobile.md`.
3. **No push.** The app sees changes only while it's open, and reconnects when it comes back to the foreground. Until then it shows the last snapshot.
4. **A photographed QR.** The codes are single-use and last 10 minutes. The Mac shows which phone just paired, with Remove, and servers list the device.
5. **The Mac listener opens local sessions to the tailnet.** That covers auto-mode Claude. It takes paired tokens only, the peer must be the same Tailscale user, it binds the Tailscale address only, server-only calls are refused, and it's off when no phone is paired.
6. **Two board renderers drift apart.** The phone draws a plain board with no motion parity. Fixture snapshots come from Rust, and the spec lists what the phone doesn't draw.
7. **Terminal reflow.** If the phone typed with its own size, the Mac's terminal would reflow. The phone always sends the session's current size.
8. **The Mac asleep.** The listener is gone while the Mac sleeps, and the phone shows that Mac's projects read-only. No keep-awake in this plan.
9. **Distribution.** TestFlight needs an App Store Connect app record and API key secrets: user steps, in S20. App Store review is out of scope.
10. **CI.** macOS runners are scarce. The iOS job runs only when `apps/ios/**` or `crates/nodus-mobile/**` changes.

## Delivery slices

Each slice is one PR. "Needs" names the slices it waits for.

### S1 · Spec 27 and the plan in the repo. Needs: none
1. Write `docs/specs/27-mobile.md` in the house style (see 18-hosted.md and 26-selection-asks.md): a summary, then sections with `MOB-` IDs in the ranges above, covering everything in this plan. Check: `grep -c '\*\*MOB-' docs/specs/27-mobile.md` is at least 60.
2. Copy `/Users/saleemhadad/Code/nodus/plans/mobile/plan.md` to `docs/specs/27-mobile-plan.md`, so it's tracked. Check: the file exists, and `diff` against the source shows only your own changes, each noted under Changes.
3. Add both to `docs/specs/README.md`. Check: `grep 27-mobile docs/specs/README.md`.
4. Put "Browser and phone clients" in spec 18's out-of-scope list, pointing to spec 27. Check: `grep -n 27-mobile docs/specs/18-hosted.md`.

### S2 · Server: a listener any board machine can run. Needs: S1
No change in behaviour. `crates/nodus-server/src/socket.rs`, `http.rs` and `dispatch.rs` take `Arc<Server>` today.
1. Pull what the socket loop and dispatch need into a `BoardMachine<G: Gate>` type: core, gate, presences, calls, terminals, hosts, uploads and the board pictures folder. Put who-may-connect behind a `Gate` trait, with its own `Who`. The server's own part (`Server`: `Auth`, hosting, updates) implements it, and answers the server's own calls and routes through it. Check: `cargo test -p nodus-server --no-fail-fast` passes.
2. Export `nodus_server::listener::{BoardMachine, Gate, listen}` (bind an address, serve). Add a test that runs it with a fake gate and a test core, and makes one `board:load` over `nodus-wire`'s client. Check: that test passes.
3. Check: `cargo clippy -p nodus-server --all-targets -- -D warnings` and `cargo fmt --all --check` pass.

### S3 · Server: pairing codes. Needs: S2
1. `Auth` makes and redeems codes (MOB-010…), with the rate limit and audit log, keeping their hashes in `<data>/pairing.json` (`pairing.rs`). Devices get a `platform`. Check: unit tests in `pairing.rs` for single use, expiry and the limit (`cargo test -p nodus-server --lib`).
2. `nodus-wire` client functions `pair_code` and `redeem`. Check: `cargo test -p nodus-wire --features client`.
3. `POST /api/pair/code` and `/api/pair/redeem` in `http.rs`, with `pairing` in `hello`. Check: new tests in `crates/nodus-server/tests/auth.rs` for single use, expiry, the limit and revoke, and one that makes a code with a device token and redeems it into a token that opens the socket; `cargo test -p nodus-server --no-fail-fast`.
4. Check: `cargo clippy -p nodus-server -p nodus-wire --all-targets -- -D warnings` and `cargo fmt --all --check` pass.

### S4 · Core: what needs you. Needs: S2
1. In `nodus-core`, `needs()` (MOB-060…) as described above. It tracks open `ask` and `show_page` calls until their `<nodus-answers>` arrives. Check: core tests for each kind, appearing and clearing (`cargo test -p nodus-core --lib needs::`).
2. `needs:list` and `ev:needs` in `nodus-wire`'s call list and in `dispatch.rs`. Check: a wire test where a waiting session shows up and then clears.
3. Check: `cargo test -p nodus-core -p nodus-server -p nodus-wire --no-fail-fast` passes, and `cargo clippy -p nodus-core -p nodus-server -p nodus-wire --all-targets -- -D warnings` and `cargo fmt --all --check` pass.

### S5 · Rust bridge for iOS. Needs: S1
1. Install the targets: `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`. Make `crates/nodus-mobile` (UniFFI proc-macros) with `Machine` (connect, proof, call, events), and **the fake machine** its tests run against: `cargo run -p nodus-mobile --example fake-machine -- --fixtures <dir>` serves canned answers, events and chat chunks on `127.0.0.1:7420` with token `dev`, and records the calls it gets (`--record`). Its fixtures are in `apps/ios/Fixtures/`, written by a Rust test from real domain values. Check: `cargo test -p nodus-mobile`.
2. Make the client crates build for iOS, putting anything that can't behind features. Check: `cargo build -p nodus-mobile --target aarch64-apple-ios-sim`, and the Rust tests linked for the simulator pass inside one (`cargo test -p nodus-mobile --target aarch64-apple-ios-sim --no-run`, then `xcrun simctl spawn booted <the machine test's binary>`).
3. `apps/ios/scripts/build-rust.sh` makes the XCFramework (phone, simulator and a macOS slice for `swift test`) and the bindings. Make `apps/ios/NodusKit` (a Swift package with a binary target): `MachineConnection` wraps the bindings, and Codable models read the domain's JSON. Check: the script runs clean twice in a row, the second time near instant, and `swift build` in `apps/ios/NodusKit` builds.
4. Swift tests of the fixtures and the fake machine. Check: `swift test` in `apps/ios/NodusKit` decodes the fixtures, and connects to the fake machine for `projects:list`.
5. Check: `cargo test -p nodus-mobile -p nodus-remote`, `cargo clippy -p nodus-mobile -p nodus-remote --all-targets -- -D warnings` (and with `--features nodus-mobile/bindgen`), and `cargo fmt --all --check`.

### S6 · iOS app shell and CI. Needs: S5
1. `apps/ios/Nodus.xcodeproj` with the three targets, folder-synchronized groups, and `build-rust.sh` run before every build (the scheme's pre-build action, then the app's first build phase). Check: `xcodebuild build -scheme Nodus -destination 'platform=iOS Simulator,name=<an iPhone on 27.2>'`.
2. Theme tokens as SwiftUI colours, light and dark, and the sparkle mark. Debug builds take `-NodusDevMachine <url> -NodusDevToken <t>`. A projects list per machine. The scheme's test action starts the fake machine (`apps/ios/scripts/fake-machine.sh`). Check: `xcodebuild test` on iPhone 27.2, iPad 27.2 and iPhone 18.5 passes, and the UI tests' screenshots (`target/nodus-mobile/screenshots`) show the fake machine's projects, in light and dark.
3. A CI job in `.github/workflows/` that builds and tests on a simulator, filtered to the paths above. Check: the job is green on the PR.

### S7 · Mac: listen for paired phones. Needs: S3
1. `nodus_server::phones` (MOB-028…MOB-048): `Phones` runs `nodus_server::listener` around the app's core with the Mac's gate (paired phones in `<userData>/phones.json`, a same-user whois check, server-only calls refused, local projects only), on its Tailscale address, port 7421, only while a phone is paired or the QR is up. It also answers `voice:transcribe` with the Mac's key (MOB-038). The Mac mints and redeems its own codes, with S3's `Codes`. Check: `cargo test -p nodus-server --test phones` (with the real core and a phone paired through a Mac code: `board:load` works for a local project, `accounts:list` and a server project are refused, `voice:transcribe` reaches a stand-in transcriber; a code redeems once into a token that connects; the limit) and `cargo test -p nodus-server --lib -- phones pairing` (another Tailscale user refused, removal closes sockets and stops the listener).
2. The Mac app starts `Phones` on macOS only, and the driver pairs through it (`{"cmd":"phones",…}`). A debug build takes `NODUS_PHONES_BIND=127.0.0.1:0` to listen on loopback (MOB-048). Check: `cargo build -p nodus` and `cargo clippy -p nodus-ui --all-targets -- -D warnings`.
3. Live: with the harness, pair a test device through the driver, then connect with `nodus-wire`'s client from a scratch test over loopback (debug builds may bind loopback). Check: `board:load` returns the seeded board.
4. Check: `cargo test -p nodus-server -p nodus-wire --features nodus-wire/client -p nodus-voice --no-fail-fast` and `cargo test -p nodus-core --lib`, plus `cargo clippy -p nodus-server -p nodus-wire -p nodus-core -p nodus-voice -p nodus-ui --all-targets -- -D warnings` and `cargo fmt --all --check`.

### S8 · Mac: Settings → Phones. Needs: S7
1. **The link and the servers' codes:** `nodus_wire::PairLink` (MOB-011), which the phone reads back in S9; `Remote::pair_code`; and `servers().pair_codes()` in the core: each server's code, or why it's left out of the QR (MOB-052). Check: `cargo test -p nodus-wire --features client --lib pair`, `cargo test -p nodus-core --lib pairing` and `cargo test -p nodus-server --test auth -- the_mac_asks` (a member's device gets a code that pairs a phone there, a dev token's server says why not, and one that's away is offline).
2. **Settings → Phones** (MOB-050…): Pair a phone, the QR (with the Mac's code and one code from each signed-in server, through step 1), the paired phones with last seen and Remove, and the Tailscale message. Check: harness screenshots of the empty, QR and paired states, light and dark.
3. Check: the QR decodes to a link that matches MOB-011's format (decode the screenshot with a scratch script, or read it through the driver).
4. Check: `cargo test -p nodus-ui -p nodus-core -p nodus-wire --features nodus-wire/client --lib`, the `auth` and `phones` tests of `nodus-server`, `cargo clippy -p nodus-ui -p nodus-core -p nodus-wire -p nodus-remote -p nodus-server --all-targets -- -D warnings` and `cargo fmt --all --check`.

### S9 · iOS: pairing and machines. Needs: S6, S8
1. **Pairing, and machines that can't be reached** (MOB-010…MOB-020, MOB-102, MOB-111, MOB-112). The `nodus` URL scheme and the pairing link: `nodus-mobile`'s `read_pair_link` and `redeem` (the machine's hello, then its code), each machine at once, the tokens in the Keychain, and the machines in the app's Settings with Remove. **Scan** is VisionKit's `DataScannerViewController`, on a device; the simulator gets **Paste Link**. **Unreachable:** "Turn on Tailscale on this phone" with Open Tailscale, on the pairing screen when no machine answers and on the projects list when none does; "Asleep · last seen" (a Mac) or "Can’t be reached · last seen" (a server); and each machine's last snapshot on disk, opened read-only. The fake machine pairs too: `GET /fake/pair-link` makes a link with a fresh code (`apps/ios/scripts/fake-machine.sh link`), `POST /api/pair/redeem` gives a token it takes from then on, and `POST /fake/spare` and `/fake/stop` give a test a machine of its own to stop. Check: `cargo test -p nodus-mobile`; `xcrun simctl openurl <device> "$(apps/ios/scripts/fake-machine.sh link)"` pairs the app, which then lists the machine; and `xcodebuild test` on iPhone 27.2, iPad 27.2 and iPhone 18.5 passes, with UI tests of Paste link, a link opening the app, Settings and Remove, nothing reachable, and screenshots with a paired fake machine stopped (away, read-only, and after a relaunch).
2. `docs/mobile.md`: install Tailscale on the phone, pair, and what the tailnet policy needs. Link it from `docs/server.md`. Check: the file exists and is linked.
3. Live recipe, `apps/ios/scripts/live-pair.py <simulator> [light|dark]`: Mac app (harness) → Settings → Phones → QR link → `simctl openurl` → the app lists the Mac and the dev server. Check: a screenshot.
4. Check: `cargo test -p nodus-mobile`, `cargo clippy -p nodus-mobile --all-targets -- -D warnings` (and with `--features bindgen`), `cargo fmt --all --check`, and `swift test --package-path apps/ios/NodusKit`.

### S10 · iOS: What needs you and projects. Needs: S9, S4
1. **The fake machine's states** (MOB-197). Beside the fixtures, `states/none` (nothing needs you, nothing works), `states/many` (more than a screen holds) and `states/box` (Box, a server), whose files stand in for the fixtures' own; each board's cards make its project's counts and waiting rows. A call with a `projectId` answers that project's file first (`answers/board/load/<projectId>.json`). The fake machine answers from one state at a time (`--state`, a spare's `?state=`, `POST /fake/state`, which sends open sockets the state's events), and `--live-times` moves the fixtures' times to now. NodusKit decodes boards' cards. Check: `cargo test -p nodus-mobile` and `swift test --package-path apps/ios/NodusKit`.
2. **The home and the iPad's columns** (MOB-102…MOB-117, MOB-210, MOB-211). What needs you from `needs:list` on every machine, kept live by `ev:needs`; Working now from the boards of the projects where something works, kept up by status and board events; the projects by machine with their counts; the gear, and + as a placeholder until S15. On an iPad, a three-column `NavigationSplitView`: the sidebar (What needs you, the machines and their projects), then What needs you or a project's tabs, then the detail. A project's tabs: Sessions (MOB-116), with Rails and Board as placeholders until S16 and S17. Check: `xcodebuild test` on iPhone 27.2 and iPad 27.2, with `HomeUITests`' screenshots of nothing, a few, many and a machine away, and `ProjectTabsUITests`' of the three tabs, in light and dark, the iPad's in portrait and landscape.
3. Check: `cargo test -p nodus-mobile`, `cargo clippy -p nodus-mobile --all-targets -- -D warnings`, `cargo fmt --all --check`, `swift test --package-path apps/ios/NodusKit`, and `xcodebuild test` on iPhone 27.2, iPad 27.2 and iPhone 18.5.

### S11 · iOS: read a session's chat. Needs: S10
1. `ChatReader` in `nodus-mobile`. Check: a Rust test turns a fixture transcript into the expected `ChatEntry` JSON.
2. The chat rows in SwiftUI, following CHAT-005…017 and CHAT-035…040, with motion kept light: following the newest row, Load earlier, and the jump-to-newest button. Check: screenshots of a long fixture chat with tool cards, an error row and an answers card.
3. Check: `cargo test -p nodus-mobile`, `cargo clippy -p nodus-mobile --all-targets -- -D warnings` (and with `--features bindgen`), `cargo fmt --all --check`, `swift test --package-path apps/ios/NodusKit`, and `xcodebuild test` on iPhone 27.2 and iPad 27.2.

### S12 · iOS: reply. Needs: S11
1. **The fake machine takes replies** (MOB-197). It keeps each session's queue and turn as a Mac does: `session:queue` (at first from the state's `queue` events), `session:enqueue` and `session:set-queue` change the queue, `session:send` starts a turn and Esc in a `session:write` ends it, and every open socket hears each change as `queue` and `status` events; `board:load` and later sockets see them too. Each machine keeps the calls it had, for `GET /fake/calls`, so a test on a spare reads its own. Fixtures: s-5's chat, which ends on a passing API error, and `states/nokey`, a Mac with no voice key. Check: `cargo test -p nodus-mobile` and `swift test --package-path apps/ios/NodusKit`.
2. **The composer:** Send, which queues while Claude works (CHAT-021); Send now (CHAT-049); Edit and Remove on queued prompts; the stop button, which sends Esc; Continue on a passing error row. All of it uses `session:send`, `session:enqueue`, `session:queue` and `session:set-queue`, and `session:write` for Esc. Check: a UI test against a spare fake machine sends, queues, uses Send now, edits, removes and stops, and the calls the spare recorded match; screenshots of the queue and the stop button.
3. **The mic:** record m4a, send it to the paired Mac's `voice:transcribe` (servers don't transcribe), and put the words in at the caret. Say so when no Mac can be reached, or it has no key (MOB-129, MOB-130). Check: a UI test with a canned transcription (a debug build's `-NodusCannedMic` records silence, with no microphone), and NodusTests for putting words in at the caret.
4. Check: `cargo test -p nodus-mobile`, `cargo clippy -p nodus-mobile --all-targets -- -D warnings` (and with `--features bindgen`), `cargo fmt --all --check`, `swift test --package-path apps/ios/NodusKit`, and `xcodebuild test` on iPhone 27.2 and iPad 27.2.

### S13 · iOS: forms, visuals and pages. Needs: S12
1. **The Rust side** (MOB-140…MOB-143, MOB-194). `nodus-visual`'s `plot` gives a chart's data as the Mac's layout groups, aggregates, orders and stacks it, for Swift Charts. `ChatReader::newest` gives each visual and form among its entries read (`shows`), `form_message` makes a form's envelope, and `Machine::download` gets a view's page (`GET /api/files/<id>`). The fake machine serves pages (`files/<id>.html`) and takes `views:call`'s `submit`, and s-2's chat has a visual, a page and a form. Check: `cargo test -p nodus-visual -p nodus-mobile` and `swift test --package-path apps/ios/NodusKit`.
2. **Forms** as native controls, with answers sent as the `<nodus-answers>` envelope (CHAT-027), sent or queued as typed words are (MOB-126). Check: a UI test fills one in, and the fake machine receives the envelope.
3. **Visuals**: stats, tables and charts in Swift Charts. Check: screenshots of s-2's visual, light and dark.
4. **Pages** full screen, loaded through `nodus-page://` into a shell frame, with `nodus.submit` reaching the machine as `views:call`'s `submit` (CHAT-031). Check: screenshots of the page full screen, light and dark, and a UI test where its submit reaches the fake machine.
5. Check: `cargo test -p nodus-visual -p nodus-mobile`, `cargo clippy -p nodus-visual -p nodus-mobile --all-targets -- -D warnings` (and with `--features bindgen`), `cargo fmt --all --check`, `swift test --package-path apps/ios/NodusKit`, and `xcodebuild test` on iPhone 27.2 and iPad 27.2.

### S14 · iOS: Claude's dialogs. Needs: S13
1. Move the CHAT-033 dialog rule from `crates/nodus-ui/src/chat/view.rs` into `nodus-terminal` as a function both apps use, and add option parsing (`❯ 1. Yes` …). Check: `cargo test -p nodus-terminal`, and the Mac's chat tests still pass.
2. `Screen` in `nodus-mobile`: `session:open` at the session's own size, a headless terminal, and the dialog with its options. Add "take the current size" to `session:open`, which can't say it today (MOB-075). Check: a Rust test feeds a recorded permission-prompt screen and gets the options back.
3. The "Claude needs you" sheet, with option buttons that send the keys, and a read-only Show terminal. Check: a UI test against a fake machine that streams a permission prompt, and the keys the fake machine receives.
4. Check: `cargo test -p nodus-terminal -p nodus-mobile -p nodus-wire --features nodus-wire/client`, `cargo test -p nodus-server --no-fail-fast`, `cargo test -p nodus-core --lib`, the Mac's chat tests (`cargo test -p nodus-ui --lib chat::`), `cargo clippy -p nodus-terminal -p nodus-mobile -p nodus-server -p nodus-wire -p nodus-core -p nodus-ui --all-targets -- -D warnings` (and `-p nodus-mobile --features bindgen`), `cargo fmt --all --check`, `swift test --package-path apps/ios/NodusKit`, and `xcodebuild test` on iPhone 27.2 and iPad 27.2.

### S15 · iOS: one line to start something. Needs: S10
1. `capture:guess` in the core and in `dispatch.rs`, reusing spec 07's guess. Check: a wire test with a stubbed guesser.
2. The + sheet: field, mic and guess chip. Change lets you pick the project. Send starts a session on the project's machine with `session:create`, as floating capture does for a server project (CAP-126, CAP-179), then opens the new card's chat (MOB-160…). Check: a UI test against the fake machine.

### S16 · iOS: rails at a glance. Needs: S10
1. The Rails tab: rails, tickets in needs order with status, Retry and Mark done on tickets that need you, and a tap that opens the ticket's session (MOB-180…). Check: screenshots of a fixture with three rails, and a test where Retry sends `rails:retry`.

### S17 · iOS: see the board. Needs: S10
1. A canvas in SwiftUI (`Canvas` plus overlays) from `board:load`, with pan, pinch and fit (MOB-200…). Check: screenshots of a fixture board at three zooms on iPhone and iPad.
2. Cards, notes, shapes, links, frames, rails as lanes, pictures, ink, view tiles and presence. Tapping a card opens its chat, and a view opens full screen. Keep it live from board events. Move any pure layout maths the phone needs (rail lanes, for example) from `nodus-ui` into `nodus-board`, so the two apps agree. Check: a fixture-vs-screenshot review, plus a test that a board event moves a card.

### S18 · iPad: change the board, with fingers and Pencil. Needs: S17
Fingers do everything. Pencil only adds ink without a tool pick (MOB-220…).
1. **With a finger:** tap selects; drag moves; a handle resizes; long-press opens Delete, Link from here and Open; an edge dot drags out a link; the toolbar adds notes and shapes. Pinch and two-finger drag always pan and zoom. Each change uses the board's own `board:save-*` and `board:remove-*` calls. Check: UI tests that do each with a simulated finger and record the calls.
2. **Ink:** the toolbar's pen lets one finger draw (two fingers still pan). Pencil draws at any time (`PKCanvasView` with `drawingPolicy` set so fingers draw only with the pen picked), and double-tap or squeeze toggles the eraser. Strokes are turned into the board's ink format and sent with `board:add-ink`. Check: a test that a finger stroke and a Pencil stroke give the expected ink JSON, plus iPad screenshots of both modes.
3. Undo for the iPad's own last change. Check: a UI test.

### S19 · iOS: join the board's call. Needs: S10
1. `CallLink` in `nodus-mobile` over `nodus-wire`'s call socket, with Opus and UDP plus the TCP fallback (SRV-187…199). Check: a Rust test against `nodus-server`'s call test server.
2. Audio through `AVAudioSession` `.playAndRecord` and `.voiceChat` (the voice-processing unit, for echo cancellation), plus `AVAudioEngine`. The call bar has Join, Mute and Leave, and who's in. The background mode is `audio` (MOB-240…). Check: a simulator test with the fake call server that joins, mutes and leaves, and a screenshot of the bar.

### S20 · TestFlight builds. Needs: S6
1. `.github/workflows/ios-testflight.yml`, started by hand. It archives, then uploads with `xcodebuild -exportArchive` and App Store Connect API key auth. The secrets are `ASC_KEY_ID`, `ASC_ISSUER_ID` and `ASC_KEY_P8`. Check: the workflow is valid (`actionlint`, if present; otherwise `gh workflow view` once it's pushed).
2. **The app's icon.** App Store Connect turns away a build with no icon, or with transparency in it. `AppIcon` is the Mac's icon, full bleed and opaque (`apps/ios/AppIcon.svg`, drawn by `apps/ios/scripts/app-icon.sh`). Check: an unsigned Release archive for a generic iOS device, made as the workflow makes it, names `AppIcon` as its icon (`CFBundleIcons`), has the build number it was given, and has a 1024 × 1024 icon with no alpha in its `Assets.car`.
3. **User steps:** register the App ID `dev.saleem.nodus.ios`, create its app record, make an Admin API key and add the three secrets (`apps/ios/README.md`, TestFlight). If they're missing, open the PR anyway, list exactly what's needed, and finish. Check: once the secrets are set, a run uploads a build.

### S21 · Mac What's new: pair your phone. Needs: S8
1. One What's new slide for Settings → Phones in `crates/nodus-ui/src/shell/whats_new/slides.rs`, made as the earlier slides are (a bumped build is needed to preview it). Check: a harness screenshot of the slide, light and dark.

## Changes to this plan

- 2026-12-09: iPad board changes work fully with a finger, not just Pencil (user, in the T-184 chat).
- 2026-12-09 (S1): `voice:transcribe` and `capture:submit` aren't on the wire. The app keeps them to itself (SRV-025), and `nodus-wire`'s call list leaves them out on purpose, so the facts above were wrong about both. The mic now goes to the paired Mac's `voice:transcribe`, which only the Mac's listener answers (S7, S12; MOB-038, MOB-129). A one-line start is a `session:create` on the project's machine, as floating capture does for a server project (S15; MOB-164).
- 2026-12-09 (S1): The Mac also listens while the pairing QR is up. Otherwise the first phone couldn't reach it to redeem its code (MOB-032; S7).
- 2026-12-09 (S1): `session:open` takes `cols` and `rows` and can't keep a terminal's size today, so S14 adds that for certain, not "if it's missing" (MOB-075).
- 2026-12-09 (S2): The server's `Gate` is its own part (`Server`: `Auth`, hosting, updates), not `Auth` alone. The gate also answers the server's own calls (`accounts:*`, `server:update`, `projects:add-github`, `views:approve`'s audit line) and routes (the setup claim, signing in, the GitHub App's manifest flow), and those need the hosting and the updater as well as `Auth`. `Auth` still tracks the open sockets, by the ids the machine gives them. `BoardMachine` is generic over its gate, and the gate's `Who` is a type of its own, so a Mac's phones needn't be a server's `Who`. `listen` gives a `Listening` that stops listening when it's dropped, which S7 uses to stop when the last phone goes (MOB-032).
- 2026-12-09 (S2), for S7: the listener turns down a call that isn't in `nodus-wire`'s `CALLS` before the gate sees it, and `Request` has no `voice:transcribe`. So S7 gives `Gate` a way to answer a call by name before that check (MOB-038). It also needs a public way to add the Mac's Tailscale names to the machine's `Host` check (MOB-036): `Hosts` is crate-private today.
- 2026-12-09 (S3): Steps 2 and 3 swapped, and the `tests/auth.rs` tests moved to the routes' step. Those tests run the real `nodus-server` binary, so they can't reach `Auth` before the routes exist, and they need the client functions to call the routes. Step 1 is checked by unit tests in `pairing.rs`, with a clock they're given, and step 4 checks clippy and fmt.
- 2026-12-09 (S3): Codes live in `<data>/pairing.json` (0600, hashes only), read on each use as `setup.json` is, so a code made just before a server update still works after it, the tries count holds across a restart, and a test can age a code. A code also dies with the device that asked for it, not only with its member, so a device revoked as it's stolen can't leave a code behind that outlives it (MOB-021). A phone pairing tells every member as a sign-in does (SRV-042; MOB-025).
- 2026-12-09 (S4): A step 3 checks the tests, clippy and fmt across the three crates, as S2 and S3 end.
- 2026-12-09 (S4): How a form is matched to its answers, which the plan left open. The core sees each `ask` and `show_page` call in the session host's MCP relay, and keeps it once its reply says it worked: a page by the `view_id` it answers, a form by the tool call's id Claude Code puts in `_meta["claudecode/toolUseId"]` (checked in the installed CLI), which is the `to` the chat sends its answers with. A form whose call isn't named is matched by its title. The answers clear it when they reach Claude, through the `UserPromptSubmit` hook, so a queued answer counts when it's handed over, whichever app sent it. A form also goes when its card is archived or its page's view is removed (MOB-063).
- 2026-12-09 (S4): `ticket` rows carry the ticket's last session and `view` rows the brain's, so the phone can open them (MOB-064, MOB-065). An action run with a question counts, as the Dock badge counts it (MOB-066).
- 2026-12-09 (S4): `ev:needs` is the core's `Event::Needs`, with the whole list. A board machine's socket sends each connection its member's own list, worked out again, and only when it changed; a setup token gets none (MOB-069). The core works the list out on status, board and project events, on forms coming and going, and every 10 seconds, since a card archived or removed in the Mac's window says nothing. For S7: the Mac app drops a server's `ev:needs` (`pass_on`), so its listener only ever sends the Mac's own.
- 2026-12-10 (S7): The Mac's gate lives in `nodus-server` (`nodus_server::phones`), not in `nodus-core`: the server crate depends on the core, so the core can't run its listener. The app (`nodus-ui`, macOS only) starts it. Its tests run the real core, in `crates/nodus-server/tests/phones.rs`.
- 2026-12-10 (S7): Steps 1 and 2 came together, and the app's side became a step of its own (now steps 2 and 4). Step 1's paired fake device pairs as a phone does, by redeeming a Mac code, so the codes had to come first. The Mac keeps its codes in memory, not in a file: S3's code logic moved into `pairing::Codes<B>`, which a server keeps in `pairing.json` (same format) and a Mac in memory.
- 2026-12-10 (S7): How the gate does what S2's note asked. `Gate::admit` is async, so a Mac can ask Tailscale's whois (cached for a minute per address). `Gate::own_call` answers a call by name before the wire's list is checked (`voice:transcribe`, and `Not available on a Mac` for the app's other calls, `updates:*` among them). `Gate::refuse_request` sees the parsed call, `watch` and the terminal's calls too, so a Mac turns down a server project's calls by any `projectId`, `sessionId`, `sessionIds`, `id` (`projects:update`, `projects:remove`) or watched project. `projects:list` and `projects:stats` answer the Mac's own projects without asking any server. No public `Hosts` was needed: the Mac's code is in the crate.
- 2026-12-10 (S7): `voice:transcribe` takes `{ audio, mimeType, projectId? }`, `audio` in standard base64, and answers `TranscribeResult`. A `projectId` naming one of the Mac's own projects hints the words with its names (VOICE-012); any other gets no hints. Tests reach a stand-in through `NodusConfig::voice_url`.
- 2026-12-10 (S7): `tailscale` is looked for in the Mac app too (`/Applications/Tailscale.app/Contents/MacOS/Tailscale`), since an app's PATH rarely has the CLI.
- 2026-12-10 (S8): Two steps became four. The link and the servers' codes came first, as a step with tests of its own: `PairLink` lives in `nodus-wire`, so the phone reads back what the Mac writes, and `servers().pair_codes()` in the core asks every server at once. A last step checks the tests, clippy and fmt, as S2…S7 end.
- 2026-12-10 (S8): The QR shows in Settings → Phones itself, in place of the Pair a phone row, not in a dialog over Settings: it's one click, and MOB-054's dialog is Settings. Done, leaving the section and closing Settings each take it down (MOB-032). The spec now says so (MOB-051, MOB-054), with the words for a QR without the Mac, for nothing to pair with, and for a server newer than the Mac (MOB-052).
- 2026-12-10 (S8): MOB-057 needs to know whether Tailscale is up even while nothing listens, so `Phones::tailscale_up` asks it (a debug build given a loopback address counts as up), every 5 s while the section shows. The driver stands in for Tailscale (`{"cmd":"phones","action":"tailscale","up":false}`), so the harness can shoot that state too, and `{"cmd":"phones"}` gives what the section last drew of the QR (`pairing`).
- 2026-12-10 (S8): The QR is drawn in Rust with `qrcode`, each module whole device pixels, and a unit test reads it back with `rqrr` (a dev-dependency). Step 3's live check decodes the harness screenshots with macOS's CIDetector and Vision, and then pairs a scratch phone from that link with the Mac and both servers.
- 2026-12-10 (S5): The fake machine came with step 1, not step 4: `Machine`'s Rust tests run against it (`tests/machine.rs` includes its module), and its fixtures came with it. Step 4 is now NodusKit's models and Swift tests, and a step 5 checks the tests, clippy and fmt, as the other slices end. The fake machine reads a fixtures folder (`hello.json`, `events.json`, `answers/<group>/<name>.json` for each call, `chats/<sessionId>.jsonl` read in a server's chunks by `nodus_transcripts::chat::read_chunk`), opens its socket only after a proof on the same connection (SRV-030), and appends each call to `--record <file>` (MOB-197). `Machine::call` sends any name with its arguments as they are, through a new `Remote::call_named` that waits as long as the Mac does for that call, so a Mac's `voice:transcribe`, which isn't a wire `Request`, goes too (MOB-038).
- 2026-12-10 (S5): Step 2 needed no features. `nodus-wire`, `nodus-remote`, `nodus-transcripts` and `nodus-terminal` build for iOS as they are: `notify` watches with kqueue there, and `nodus-platform`'s Mac-only code is already limited to `target_os = "macos"`, so Risk 1 didn't happen. `nodus-mobile` depends on all four from the start, so a change that breaks one for iOS fails step 2's check. Its Rust tests also link for the simulator and pass inside it, talking to the fake machine on the Mac's loopback, so the check runs them there too.
- 2026-12-10 (S5): The XCFramework has a third slice, `macos-arm64`, because `swift test` runs NodusKit's tests on the Mac, not in a simulator. `nodus-mobile` stays an ordinary `lib`: `build-rust.sh` makes its static library with `cargo rustc --crate-type staticlib` (release, or `--debug`), so the workspace's other builds don't link a 112 MB `.a` each time. It also builds the fake machine for NodusKit's tests. The bindings come from `nodus-mobile`'s own `uniffi-bindgen-swift` (`--features bindgen`, so the generator's UniFFI is always the library's), with the FFI module `nodus_mobileFFI` in a folder of its own under the framework's `Headers`. The bindings and the framework are made again only when the library or the script is newer, and copied only when they differ. NodusKit holds the Codable models as well as the wrapper, so step 3 checks that it builds, and step 4 is its tests. The fixtures' paths are `/Users/example/…`, which `scripts/prepush.sh` allows.
- 2026-12-10 (S5): NodusKit's tests use Swift Testing. `FixtureTests` decodes each fixture, and fails when the Rust test writes a fixture no Swift test reads. `FakeMachineTests` (macOS only) starts the fake machine built by `build-rust.sh` on a free port (`NODUS_FAKE_MACHINE` names another build), and goes through the Rust `Machine` for `projects:list`, the socket's events, other answers and a token turned down.
- 2026-12-10 (S6): The pre-build phase is two. NodusKit, a package, compiles before any of the app target's own phases, so a phase alone made a Rust change land one build late. The scheme's pre-build action runs `build-rust.sh` before anything compiles. When it fails, Xcode 26 and 27 stop the build, and the action prints cargo's errors (its output also goes to `target/nodus-mobile/pre-build.log`). The app's first build phase runs it again, near instant, for a build that doesn't go through the scheme, such as `xcodebuild -target` (MOB-193). A Debug build makes the Rust core with `--debug`. Under Xcode, `build-rust.sh` starts over with a terminal's environment: Xcode exports the phone's `SDKROOT` and deployment target, which built the Mac slice against the wrong SDK and changed what cargo fingerprints. It keeps the folder its PATH found cargo in, since GitHub's runners have Homebrew's rustup, not `~/.cargo/bin/cargo`. It also remakes the framework when the profile changes, since the other profile's libraries can be older than it.
- 2026-12-10 (S6): The UI tests' fake machine comes from `apps/ios/scripts/fake-machine.sh`, which the scheme's test action runs before and after the tests. It listens on a free port and writes its address to `target/nodus-mobile/fake-machine/url`, which the tests read through `#filePath`, as the simulator shares the Mac's files. xcodebuild runs a test action's pre- and post-actions once per simulator, at their own times, so the script counts its users and the last one out stops it (MOB-197).
- 2026-12-10 (S6): A debug build also takes `-NodusAppearance light|dark`, over the system's appearance, and the UI tests' screenshots use it. Setting the device's appearance from a test (`XCUIDevice.appearance`) was missed by simulators xcodebuild had just booted, whose "dark" shots came out light, and asking again every few seconds didn't help on CI's runner. Each test then waits until the app's background is `Theme.window` in that look. Screenshots go to the test's results and to `target/nodus-mobile/screenshots`, which CI uploads (MOB-196).
- 2026-12-10 (S6): Theme colours are `ThemeColor`s, `ShapeStyle`s that resolve by the appearance they're drawn in, each naming its field in `tokens.rs` or variable in `theme.css`. A project's colour is its folder's front on the Mac, from `folder_icon.rs`. NodusTests read the three files and check every colour, so CI's iOS job also runs when one of them changes (MOB-195, MOB-198).
- 2026-12-10 (S6): The projects list leaves archived projects out, and lists the rest flat in the Mac grid's order (most recently opened, then newest). Project groups aren't drawn yet; S10 can add them with `groups:list`. A project opens to its name and counts, as a stand-in for S10's tabs, and the iPad's detail says `Pick a project` beside the sparkle. With no machine, the list says `No machines yet` and where pairing starts (MOB-110). `-NodusDevToken` defaults to `dev` (MOB-196).
- 2026-12-10 (S20): A step for the app's icon came in as step 2, so the user steps are now step 3. The app had no icon, and App Store Connect turns a build away without one. The archive isn't signed: the export signs it with the API key, with a cloud-managed distribution certificate and an App Store profile Xcode makes, so CI needs no certificate, profile or registered iPhone. For that the key needs the Admin role, and the App ID has to be registered by hand, since an export doesn't register one. The team is the Mac release's `APPLE_TEAM_ID`, so the workflow needs four secrets, one of them set already. Each build's number is its run's number (`manageAppVersionAndBuildNumber` off). The user steps are in `apps/ios/README.md` (TestFlight) (MOB-199).
- 2026-12-10 (S9): Five steps became four. Pairing, Scan and Paste link, and machines that can't be reached came as one step (now step 1), because they share the machines' store: the pairing screen's "nothing reachable" (MOB-017), Settings' "last connected" (MOB-019) and "Asleep · last seen" (MOB-111) all read its last-seen time, and the away screenshots need a paired machine to stop. The docs are step 2, the live recipe step 3, and a step 4 checks the tests, clippy and fmt, as the other slices end.
- 2026-12-10 (S9): The fake machine pairs as a Mac does (MOB-197): `GET /fake/pair-link` makes a link with a fresh single-use code, naming it as the Mac its hello says it is (`?as=server` for a server), `POST /api/pair/redeem` answers a token it takes from then on, and a redeem is recorded as the call `pair:redeem`, without the code. Every simulator in a test run shares one fake machine, so a test that needs a machine to go away asks for a spare of its own (`POST /fake/spare`) and stops that (`POST /fake/stop`).
- 2026-12-10 (S9): `simctl openurl` with a `nodus://` link asks `Open in “Nodus”?` the first time on a simulator, and simctl can't answer it. The UI tests open links with `XCUIDevice.system.open` and answer it through SpringBoard; once it's been answered on a simulator, `simctl openurl` goes straight into the app, which is how step 1's check runs.
- 2026-12-10 (S9): `MachineStatus` gains `token_refused`, so a machine that turned the phone's token down (the phone was removed on the Mac) says `It turned this phone down. Pair it again.` instead of `Asleep` (MOB-111).
- 2026-12-10 (S9): "Turn on Tailscale on this phone" also shows on the projects list while no paired machine can be reached, not only on the pairing screen (MOB-017, MOB-111). Tailscale's iOS app documents no URL scheme for opening it, so Open Tailscale tries `tailscale://` and falls back to its App Store page.
- 2026-12-10 (S9): Pairing again with a machine the phone has (MOB-020) revokes the old device once the new token is in, not before, so a code that fails never leaves the phone with neither.
- 2026-12-10 (S9): For now a snapshot (MOB-102) is a machine's hello, projects and counts, since that's all the app reads yet. S10…S17 add needs, boards, sessions and chats to it as they read them.
- 2026-12-10 (S9): The iOS CI job clears `target/nodus-mobile/Nodus.xcresult` and the screenshots before it tests. rust-cache brings `target/` back, and once a cache held the last run's result bundle, xcodebuild refused to start (`Existing file at -resultBundlePath`), and old screenshots would have gone up with the new.
- 2026-12-10 (S10): Two steps became three. The fake machine's states came first, as a step with tests of its own, since every screenshot needs them. The home and the iPad's columns came as one step: the home is the split view's first column, which an iPhone stacks, and the iPad's list beside the sidebar is What needs you. A last step checks the tests, clippy and fmt, as the other slices end.
- 2026-12-10 (S10): The fake machine's states (MOB-197). Each state's boards make its counts and waiting rows (`tests/fixtures.rs`), so what the phone shows agrees with itself. For that the fixtures' Website lost a waiting session no need listed, and Shop's counts follow its board's cards (a terminal, an archived card, a rail's session). Live times move each fixture time (`since`, `at`, `createdAt`, `openedAt`, `updatedAt`, `archivedAt`) by as long as it's been since the fixtures' moment, so the screenshots read `12m`, not a year; a spare's are now as it starts. `apps/ios/scripts/fake-machine.sh` starts the UI tests' with them. The `none` state's events also say the waiting and working sessions are done and Shop's board changed, so a test sees the Sessions tab follow the machine's events.
- 2026-12-10 (S10): `-NodusDevMachine` can come more than once (MOB-196), so a test shows a Mac and a server together without pairing each.
- 2026-12-10 (S10): No call says when a turn began: the status hooks keep no time, and `board:load` has none. So Working now counts a turn from when the phone saw `ev:status` say working, and a turn already under way when the phone first looked shows no time, only Claude's last line (MOB-109). Adding the time to the core's cards is for a slice of its own, if it's missed.
- 2026-12-10 (S10): Until a session's chat comes (S11), a row of What needs you or Working now opens its project, and the iPad's detail shows the project's colour, name, machine and counts (S6's stand-in). + is there, disabled, until S15.
- 2026-12-10 (S10): An iPad in portrait tucks a three-column split view's sidebar behind its button, as Mail does. So on an iPad the gear and + sit over the detail, where the top right is in either orientation (MOB-114), and with no machine yet the list column says `No machines yet` with Paste Link, not the hidden sidebar (MOB-210). The UI tests open the sidebar where they need it (`Columns.showSidebar`).
- 2026-12-10 (S10): MOB-116's dot has the board's three colours, working, waiting and done; the board has no idle colour, so the spec no longer names one.
- 2026-12-10 (S10): A machine that doesn't know `needs:list` (MOB-070) is one that answers it `Not available on a server`, as a server from before turns down any call it doesn't know (SRV-025), or with words naming the call.
- 2026-12-10 (S10): `Look.waitForIt` samples 6 points in from the screen's left edge, the margin beside a list's cards: a full list, as `many` is, covers the middle the samples used to read.
- 2026-12-10 (S11): `Load earlier` shows more of what was read, not more of the transcript (MOB-122). `session:chat` only reads on from where its first read began, the transcript's last 16 MiB (CHAT-002), so nothing reads further back without a new call. `ChatReader` keeps every row of that read in a `ChatLog`, as the Mac's chat does for a server's card, and reads every piece before it says the chat changed, so a long chat opens whole. Swift asks for the newest 60 entries with the total (`newest(count)`), then 60 more at each `Load earlier`, so what crosses to Swift on each change stays small however long the chat is. The fixtures gained s-3's long transcript, with a row of each kind the phone draws, and `chat-entries.json`, one entry of each kind for NodusKit's models (MOB-192).
- 2026-12-10 (S11): A step 3 checks the tests, clippy and fmt, as the other slices end.
- 2026-12-10 (S11): `ChatReader::newest` also says what each of the user's messages shows (`shown`), worked out by `nodus_domain`'s own rules: a mention's context and an attachment's left out (CHAT-062, CHAT-069), a doc's ask drawn short (DOC-085), and a coordinator's report as quiet rows (COORD-052). The phone draws what the Mac draws without porting those rules to Swift (MOB-120).
- 2026-12-10 (S11): Until S13, forms, charts, pages and consultations show as cards with their title and how they stand; a page card has CHAT-028's words. Fenced code is plain, without the Mac's lexer. Continue on an error row comes with replying (S12, MOB-131). The working line (MOB-124) came with the chat, with `Claude needs you` while Claude waits on the user.
- 2026-12-10 (S11): Chats join the snapshot (MOB-102, MOB-132): the newest 60 entries of the 20 chats opened most recently, so an away machine's chat opens read-only.
- 2026-12-10 (S11): A row of What needs you or Working now about a session opens its chat: beside the list on an iPad, and over its project on an iPhone (`preferredCompactColumn`), so Back goes to the project. A ticket or a view with no session still opens its project. `ProjectTabsUITests` opens Shop by its row now.
- 2026-12-10 (S11): NodusKit links AppKit, ApplicationServices, AVFoundation, CoreGraphics and UserNotifications for its macOS slice only. `ChatLog` brings `nodus-platform`'s Mac code into the link, which `swift test` needs on the Mac; the phone's slices build that code out.
- 2026-12-10 (S11): The UI tests' `Look.background` samples in points of the screen as it's turned. A landscape screenshot keeps its pixels the portrait way round, so on an iPad in landscape it used to sample near the screen's edge, inside whatever was there.
- 2026-12-10 (S12): Two steps became four. The fake machine came first, as a step with tests of its own: the composer's UI test needs a machine whose queue and turn follow what the phone sends, or nothing it queues would show. Every simulator shares one fake machine and its record file, so each machine also keeps its own calls (`GET /fake/calls`), and the UI tests read their spare's. A session's queue comes from the state's `queue` events, not `answers/session/queue.json`, which every session would have shared. The mic is step 3, and a step 4 checks the tests, clippy and fmt, as the other slices end.
- 2026-12-10 (S12): Send is the stop button only while Claude works and the field is empty: words typed meanwhile turn it back into Send, which queues them, so a phone never needs both buttons beside a narrow field (MOB-128). `Edit` puts a queued prompt after any words already in the field, where the Mac's replaces them, so nothing typed on a phone is lost; words that fail to go come back to an empty field (MOB-126, MOB-127). The queue shows each prompt on one line by `nodus-mobile`'s `queued_line`, the domain's own rules for a mention's context and what a message carries (CHAT-062, CHAT-071), so Swift doesn't port them. A drag down the chat, or a tap on it, puts the keyboard away; the iPad's UI tests use that tap, as its keyboard covers most of the chat in landscape.
- 2026-12-10 (S12): The composer makes the chat's list shorter, and S11's long-chat test then sometimes tapped `Load earlier` while the list still glided, which only stops it, or while the button sat under the navigation bar's glass, which took the tap. The test pulls the list right to its top, waits for the button to be still, and taps again if nothing loaded.
- 2026-12-10 (S12): The mic's UI tests can't use a microphone: a simulator's comes from the Mac's, behind a macOS permission, and CI's runners have none. A debug build's `-NodusCannedMic` records half a second of silence, written by `AVAudioFile` with the microphone's own settings, so what reaches the fake machine is a real m4a; `-NodusCannedMic denied` stands for a microphone that isn't allowed (MOB-196). The words come from the fake machine's canned `voice:transcribe`, and `states/nokey` gives VOICE-011's. The real `AVAudioRecorder` path isn't run by a test.
- 2026-12-10 (S12): The mic goes to the session's own machine when it's a Mac, else to a paired Mac the phone can reach, and sends the `projectId` only to the session's own Mac, whose projects hint the words (MOB-129, VOICE-012).
- 2026-12-10 (S12): With the keyboard up, the chat's list was left past its foot, blank above the composer. While the chat follows its newest row, it scrolls back to the foot whenever the keyboard, the composer or the queue changes how much of the list shows (MOB-122).
- 2026-12-10 (S13): Two steps became five. The Rust side came first, as a step with tests of its own, since forms, charts and pages all read through it; forms, visuals and pages are a step each; and a last step checks the tests, clippy and fmt, as the other slices end.
- 2026-12-10 (S13): A chart crosses to Swift as its data, not its spec. `nodus-visual`'s new `plot` module groups, aggregates, orders and stacks it as the Mac's layout does (`prepare`, and the dot and slice data now pulled out of `layout`'s `dots` and `arc` for both), and Swift Charts draws the axes, ticks and legend. The grammar's rules stay in one place, and a stacked bar arrives with each segment's span. Its palette is the Mac's (`VisualTheme`), checked by NodusTests against scene.rs.
- 2026-12-10 (S13): `ChatReader::newest` reads each visual and form among the entries it gives (`shows`, as `shown` is for the user's messages), so a spec never crosses to Swift and back: a table built from rows would lose its columns' order in a Swift dictionary. A form's answers are made in Rust too (`form_message`, `nodus_visual::answers_json` and `Answers::to_message`), from the form's spec and what Swift picked and wrote.
- 2026-12-10 (S13): `nodus.submit` is the machine's, not the phone's. A Mac or a server answers it as `views:call`'s `submit`, making the envelope `to` the view and handing it to the session that put the view up, sent or queued (`Views::call`, CHAT-031). So the phone sends every bridge call, `submit` among them, as `views:call` (MOB-143), and never makes a page's envelope itself.
- 2026-12-10 (S13): A view's page comes ready from its machine: `GET /api/files/<viewId>`, which serves it with the board's theme.css and the page's bridge.js already in its head (VIEW-022), so the phone doesn't add the theme itself. `Machine::download` is `nodus-remote`'s `download`. The bridge talks to its `parent`, and ignores what doesn't come from it, so a page can't be the web view's top document: as on the Mac (`views/shell.rs`), a shell page holds it in a sandboxed frame and relays its messages (MOB-194).
- 2026-12-10 (S13): A form keeps what's picked and written in the chat's reply, not in its row, so a row that scrolls out of the lazy list and back keeps it; sent, it shows answered at once, and opens again as it was if the send fails. Its written answers take Return as a new line, so the keyboard has `Done` over it (MOB-140).
- 2026-12-10 (S13): Since S11 the chat's list was left scrolled 16 points sideways once it followed the newest row with the keyboard put away (S12's iPad shots show it): following lines the list's leading edge up with the chat's, and the list was inset by the column's margin. The list now spans the chat and each row keeps to the column; the forms UI test checks the margin.
- 2026-12-10 (S13): A page's bridge answers on the phone where only the phone can: `openUrl` opens the link on the phone (the machine's own would open it on the Mac), and `openSession`, `startSession` and ticket drags, which the Mac's board answers itself, say `This works on the board on your Mac`. Every other call, `submit` among them, is `views:call`. A page's live events (`ev:view`: new data, state, results) aren't passed on yet: a page put up from a chat rarely needs them, and S17's view tiles bring them with the board.
- 2026-12-10 (S13): The page screen's screenshots can't wait for `Theme.window` (MOB-196), since the page covers the window: the page tests wait for the page's own ground instead, theme.css's `--nodus-bg` in that look, which also shows the board's theme reached the page.
- 2026-12-10 (S13): s-3's `ask` in the fixtures (S11) wasn't a form the board would take (`id`, `question` and `options`, not `title` and `choices`), so read as a form it couldn't be shown. It's the grammar's now, and a Rust test checks that no fixture chat's visual or form reads as broken. A form's header carries its `chat-form-<id>`, with its title and `Answered`; a card's own identifier would stand in for its fields'.
- 2026-12-10 (S13): HomeUITests' many-needs test scrolled with a swipe on a row, which a loaded simulator took as a tap that opened the row's project; it drags now. With load averages of 300–800 from other sessions' simulators, batches of 2–5 UI tests on both simulators kept each `xcodebuild test` under 10 minutes; ReplyUITests on the iPad once missed its working line under that load and passed alone.
- 2026-12-10 (S14): The dialog rule and its reading are `nodus_terminal::dialog` (`shows_dialog`, `screen_text`, `read_dialog`). Its tests read Claude Code's own output, recorded from a real 2.1.281 at 100×30 (`crates/nodus-terminal/tests/fixtures/claude/`: its trust check before and after ↓, a Bash permission prompt, and the screen once it was answered). In that version the trust check is a picker with no numbers, `❯ No, exit` first, so MOB-146's arrows are needed; a numbered option is picked by its number at once (pressing `1` in the recorded prompt ran the command). A dialog's options are read under the rule that opens it, so the user's own prompt above, which also starts with `❯`, never reads as one; a line under an option, further in, is its `detail`: a long label's rest or what the option means (MOB-145).
- 2026-12-10 (S14): `session:open` without a size (MOB-075) leaves the connection with no size of its own on the machine, rather than taking the terminal's size as its own: its typing then never resizes the terminal, as a connection without the session open never did (SRV-144), so the phone needn't say each `ev:pty-size` back with `session:resize`, and can't race one (MOB-076). It doesn't start a session that isn't running (`live` false), so a phone that only reads a chat never resumes Claude; the phone opens the screen while the card runs, and again when it starts. The core's `SessionsApi::open_as_it_is` answers it, and `SessionsApi::size` gives the size a running session has, which the socket says first. A Mac says no `ev:pty-size` when its own window resizes one of its sessions (only a server's socket says it), so on a Mac the phone's screen keeps the size it opened at until it opens the session again (MOB-076).
- 2026-12-10 (S14): `Screen` gets its session's output from its `Machine`, in Rust: `pty-data` and `pty-size` never cross to Swift, and the screen opens again when the machine connects again. The machine sends the size, then the open's answer, then what's new, but the answer and the events reach the phone by different ways, so output that comes during the open is held, and a size that comes after the answer, before any new output, puts the replay in again at that size. Swift hears only when the dialog changes. An option is picked by its words from the dialog as it shows when pressed, so a dialog that changed meanwhile isn't answered with another option's keys (MOB-146).
- 2026-12-10 (S14): While a dialog shows, the composer holds what it would type in at Claude's prompt, as the Mac's does (CHAT-033): `session:send` types the words and Return into the terminal, which would answer the dialog. What would be queued is queued (MOB-149).
- 2026-12-10 (S14): The fake machine's `states/dialog` has s-1 asking, in nodus-terminal's recording of a real permission prompt (`screens/s-1.ansi`); `tests/fixtures.rs` copies it byte for byte (`Writer::raw`), and `.gitattributes` keeps `*.ansi` out of line-ending conversion.
- 2026-12-11 (S14): Three steps became four: a last step checks the tests, clippy and fmt, as the other slices end.
- 2026-12-11 (S14): The sheet has a close button (×, `Later`) beside its title, since a swipe on a sheet that scrolls moves its content; closed, it waits in the chat's header (MOB-149). It opens at full height, so the question, the options and `Show terminal` all show at once. Show terminal draws each row on a line of its own, cut at the edge rather than wrapped: a rule's glyphs come from another font, a little wider, and a wrapped row put every row under it out of line (MOB-147). The chat opens the session's screen only while its card runs and its machine is there, and closes it as the chat closes (MOB-077).
- 2026-12-11 (S14): `ShowsUITests.testAFormsAnswersReachTheMachine` fails on a fresh iPad Pro 11-inch (M5) simulator with an Arabic keyboard added: once the note field has the keyboard, the chat's list shows blank, and `form-text-2` is never there to type into. S13's own Swift fails the same way on that simulator (checked by putting S13's files back), so it isn't S14's; it passes on the iPhone.
