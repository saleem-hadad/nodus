# 27 · Nodus on iPhone and iPad

Designed after 1.0.59 (T-184); none of it is built yet. One universal iOS app reaches the same machines the Mac app does. From an iPhone or an iPad you see what needs you across all your boards, read a session and answer it, talk to Claude, and start something in one line. On iPad you also see the board and change it, with a finger or with Pencil. On either you can join a board's call. It works the same for a project on a Nodus server (18) and for a project on your Mac, because the Mac app now answers the phone over the server's protocol.

How it's built, and in what order, is the plan beside this file: [`27-mobile-plan.md`](27-mobile-plan.md), slices S1…S21, one pull request each. Each slice names the IDs here that it covers. When it's built, it rewrites those items to say what the code does, as every spec does.

The decisions (T-184's ideation, 2026-12-09; the plan has them as a table):
- **One universal app.** The remote comes first on both devices; on iPad the list and the chat sit side by side. The board comes next.
- **The Mac answers too.** The Mac app listens on its Tailscale address and speaks a server's protocol. One QR scan pairs the phone with the Mac and with every server the Mac is signed in to.
- **No notifications.** What needs you shows a count while the app is open. Push is an idea for later.
- **SwiftUI on the Mac app's own Rust client code** (`nodus-wire`, `nodus-remote`, `nodus-transcripts`, `nodus-terminal`) through UniFFI.
- **A native board.** SwiftUI draws it from the board data the machine sends. Views and pages show in a web view, and ink uses PencilKit.

Sources (all new; the slice that makes each is in brackets):
- `crates/nodus-server/src/listener.rs`: `BoardMachine`, `Gate`, `listen`, the listener any board machine runs [S2]; `auth.rs` and `http.rs`: pairing codes and their routes [S3]
- `crates/nodus-core`: what needs you [S4], the Mac's gate and its paired phones [S7], `capture:guess` [S15]
- `crates/nodus-ui/src/settings/`: Settings → Phones [S8]; `crates/nodus-ui/src/shell/whats_new/slides.rs`: its slide [S21]
- `crates/nodus-terminal`: the dialog rule both apps use (CHAT-033) and its options [S14]
- `crates/nodus-mobile/`: the UniFFI library (`Machine`, `ChatReader`, `Screen`, `CallLink`) and the fake machine [S5, S11, S14, S19]
- `apps/ios/`: `scripts/build-rust.sh`, `NodusKit/` (the Swift package), `Nodus.xcodeproj`, `Fixtures/` [S5, S6]
- `docs/mobile.md`: Tailscale on the phone, pairing, the tailnet policy [S9]

## Summary

```
 iPhone / iPad                            Tailscale
┌─────────────────────────────┐  :7421   ┌─ your Mac ─────────────────────────┐
│ SwiftUI screens             │◄────────►│ Nodus app                          │
│  └─ NodusKit (Swift)        │          │  ├─ core ── host (local sessions)  │
│      └─ NodusCore (Rust,    │          │  └─ listener (paired phones only)  │
│         UniFFI):            │          └────────────────────────────────────┘
│         nodus-wire,         │  :7420   ┌─ each Nodus server (18) ───────────┐
│         nodus-remote,       │◄────────►│ nodus serve                        │
│         nodus-transcripts,  │          │  └─ the same calls, plus pairing   │
│         nodus-terminal      │          └────────────────────────────────────┘
└─────────────────────────────┘
```

The phone is one more client of the wire (18 SRV-022…SRV-027). It speaks to each machine directly: to a server as a member's device, and to the Mac through the listener the Mac runs around its own core. The calls are the ones the Mac app already makes, plus a few new ones (§4). Nothing the phone does goes through another machine.

## 1 · Pairing

- **MOB-010** **One scan pairs.** Settings → Phones on the Mac shows a QR (MOB-051). Scanned, it pairs the phone with that Mac and with each server the Mac is signed in to. The phone never signs in with GitHub and never asks for an address.
- **MOB-011** **The pairing link.** The QR holds `nodus://pair#<payload>`, where the payload is base64url JSON, unpadded: `{ "v": 1, "mac": { "url", "name", "code" }, "servers": [{ "url", "name", "code" }] }`.
  - `url` is `http://<address>:<port>`. For the Mac it's its Tailscale address and port 7421 (MOB-031). For a server it's the address the Mac connects to it on (01 `ServerRecord`).
  - `name` is the Mac's computer name, or the server's name from its hello.
  - `mac` is null when the Mac can't listen (MOB-057), and `servers` is empty when no server gave a code (MOB-052).
  - The codes sit in the fragment, which never goes in a request, so they stay out of logs.
  - A `v` the phone doesn't know says `This code is from a newer Nodus. Update the app.`
- **MOB-012** **The codes.** Each code is 32 random bytes as base64url. It's single-use and dies 10 minutes after it's made. Each machine keeps only its SHA-256, as it keeps tokens (18 SRV-042), and a fresh QR makes fresh codes.
- **MOB-013** **Opening the link.** The app registers the `nodus` URL scheme (`apps/ios/Info.plist`), so the system Camera opens it with the link, and a link opened while the app runs starts pairing at once. The app's own `Scan Code` (VisionKit's `DataScannerViewController`, QR codes only) reads the same QR, and takes the first code that holds a `nodus://pair#` link; it's offered only where VisionKit can scan, with `Allow the camera for Nodus in Settings.` when the camera isn't allowed. Where there's no camera, as in the simulator, `Paste Link` takes the link as text, with a Paste button. With no machine yet, the projects list offers both under `Scan the code in Nodus on your Mac: Settings → Phones.`, and Settings offers them under `Pair`.
- **MOB-014** **Redeeming.** For each machine in the link, in parallel, the phone asks `GET /api/hello`, then `POST /api/pair/redeem { code, deviceName, platform }` (MOB-022), and keeps the token it gets.
  - `deviceName` is the phone's name as iOS gives it to the app (the model's name, `iPhone` or `iPad`, unless the app may read the name the user gave it).
  - `platform` is `iphone` or `ipad`.
- **MOB-015** **Each machine on its own.** A sheet, `Pair This Phone`, lists each machine with `Mac` or `Server` as it goes: `Pairing…`, `Paired`, or why not, in the machine's words (`That code has expired or was used. Show a new one on your Mac.`) or `Can’t reach <name>` when nothing answers within 10 seconds. One machine failing never stops the others. Once one machine is paired, `Done` closes the sheet (What needs you, MOB-103, comes in S10); until then it's `Cancel` or `Close`. A link that can't be used says why instead: MOB-011's words, or `There’s nothing to pair with in this code.`
- **MOB-016** **Proof before a token.** Before any request that carries a machine's token (the WebSocket, the call socket, files), the phone makes the machine prove it keeps the token's hash (18 SRV-030), as the Mac app does. A machine that can't prove it gets nothing, and the phone says SRV-030's words. The code itself goes on trust, as the setup code does (SRV-030's last point), to the tailnet addresses the link names.
- **MOB-017** **Nothing reachable.** When no machine in the link answers, the screen says `Turn on Tailscale on this phone` and `Your Mac and servers are on your tailnet. Sign in to Tailscale here as on your Mac.`, with `Open Tailscale` and `Try Again`. Tailscale's app documents no URL scheme, so `Open Tailscale` tries `tailscale://` and opens its App Store page when nothing takes it. The codes stay good for their 10 minutes, so `Try Again` redeems the machines that didn't answer with the codes they have. The projects list says the same, without `Try Again`, while no paired machine can be reached (MOB-111).
- **MOB-018** **Tokens on the phone** go in the iOS Keychain, one generic password per machine (service `dev.saleem.nodus.ios.machine`, account the machine's `url`), with `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`. They never go in a backup, a file, `UserDefaults` or a log. The machines themselves (`url`, name, kind, when they paired and were last seen) are kept in `machines.json` in the app's Application Support, and a machine whose token isn't in the Keychain, as on a phone restored from a backup, is left out, so it pairs again.
- **MOB-019** **Machines on the phone.** The gear, top right beside + (MOB-114), opens the app's Settings. It lists each paired machine: its name, `Mac` or `Server`, its address, and `Connected now` or `Last connected <time>` (MOB-111's time), with `Remove`. `Remove` asks first (`Remove <name>?`), then forgets the machine, its token and its snapshot on this phone. On a server it can reach, it also revokes this device first (`devices:revoke` with this device's id, the one `devices:list` marks `current`). A Mac's phones are removed in its own Settings → Phones (MOB-056), which the question says for a Mac.
- **MOB-020** **Pairing again.** A link naming a machine the phone already has (by its `url`) replaces that machine's token. On a server, once the new token is in, the old device is revoked with its own token, as MOB-019 does, so a code that fails never leaves the phone with neither.
- **MOB-021** **`POST /api/pair/code`** on a server takes a device token, proved first (SRV-030), and answers `{ code, expiresAt }`: a code bound to that device's member. A setup token gets 403, and so does the dev token, which has no member to bind a code to. A code dies with its member (SRV-040) and with the device that asked for it: a device revoked as it's stolen can't leave a code behind that outlives it.
- **MOB-022** **`POST /api/pair/redeem { code, deviceName, platform }`** takes no token. A live code answers `{ token }`: a new device token (32 random bytes, SRV-042) for the code's member. The code is then used up.
  - The device is kept as any device is: the token's SHA-256, the member, its name, its Tailscale identity (`tailscale whois` of the address it came from), when it was made and last seen, plus its `platform`.
  - A code that's unknown, used or expired gets 401 `That code has expired or was used. Show a new one on your Mac.`
  - A body over 64 KB is refused, as any is (SRV-022).
- **MOB-023** **Limits.** A server takes 10 redeem tries an hour, right or wrong, as it takes the setup code's (SRV-060). Past that it answers 429 `Too many tries. Wait an hour, then show a new code.` without looking at the code.
- **MOB-024** **The audit log** (SRV-210) gains `pair.code-made` (the member and the device that asked), `device.paired` (the new device, its platform, and the member whose code it was) and `pair.refused` (a wrong, used or expired code, a code whose member or asking device is gone, or a try past the limit, with the address it came from).
- **MOB-025** **Phones are devices.** `devices:list` gains `platform` (`iphone`, `ipad`, or none for an app) and Settings → Servers → Devices shows it after the name (UI-324). `devices:revoke` revokes a phone like any device and closes its sockets at once, its call socket included (SRV-042, SRV-188). Removing its member revokes it too (SRV-040). A phone pairing tells every member `<name> signed in on <device>`, as a sign-in does (SRV-042), so a photographed code that was used would be noticed.
- **MOB-026** **Which servers pair.** The hello's `features` gains `pairing` (SRV-222). The Mac asks a server for a code only when it says `pairing`; one that doesn't is left out of the QR and named under it (MOB-052).
- **MOB-027** **The phone is its member.** On a server, what the phone does is its member's, as on any of their devices: presence shows their login (SRV-180), prompts it sends record them (SRV-142), and what it makes records `createdBy` (SRV-183).
- **MOB-028** **The Mac's own codes.** The Mac's listener answers `POST /api/pair/redeem` for the codes the Mac makes, with MOB-022's answers and MOB-023's limit. It has no `POST /api/pair/code`: Settings → Phones makes the Mac's codes in the app (MOB-051).
- **MOB-029** **The tailnet.** The phone needs Tailscale, signed in as the same user as the Mac. SRV-029's policy already lets a member's phone reach their own Mac (`autogroup:self`) and the servers on `tcp:7420`. A call's audio over UDP needs `udp:7420` to the servers too (SRV-194). `docs/mobile.md` says how to install Tailscale on the phone, pair, and what the policy needs, and `docs/server.md` links to it.

## 2 · The Mac's listener

- **MOB-030** **The Mac answers phones.** The Mac app runs the server's listener (`nodus_server::listener`) around its own core, with a gate of its own. A phone reaches the Mac's projects with the same routes, frames and calls as a server's (SRV-022…SRV-027): `/api/hello`, `/api/prove`, `/api/ws`, `/api/files/<id>`, and `/api/pair/redeem` (MOB-028).
- **MOB-031** **Where.** It listens on the Mac's Tailscale IPv4 address (`tailscale ip -4`), port 7421, so a server on the same Mac keeps 7420. It never listens on `0.0.0.0` or a LAN address. It's plain HTTP, as a server is (SRV-021), because Tailscale's WireGuard encrypts it. When Tailscale comes up after the app, it starts listening within 5 s, as SRV-020's server does.
- **MOB-032** **When.** It listens only while at least one phone is paired or the pairing QR is up (MOB-051), because the first phone redeems its code there. When the last phone is removed and no QR is up, it stops, and nothing on the Mac listens.
- **MOB-033** **Who gets in.** Only the tokens of phones paired with this Mac, kept as their SHA-256 in the Mac's userData (`phones.json`, 0600), each with its name, platform, Tailscale identity, and when it paired and was last seen. There's no dev token and no setup token.
- **MOB-034** **The same Tailscale user.** Before a token gets in, and before a code is redeemed, the listener asks Tailscale's whois who is at the peer's address. Only a peer whose Tailscale user is the Mac's own gets in. A tagged machine, or another person's device, gets 403 even with a good token.
- **MOB-035** **Proof.** The listener answers `GET /api/prove` (SRV-030) for its phones' token hashes, so a phone checks it's the Mac before sending a token.
- **MOB-036** **The `Host` check** is SRV-021's: a request whose `Host` isn't `localhost`, `127.0.0.1`, the Mac's Tailscale address or its MagicDNS names (full and short) gets 403.
- **MOB-037** **What it answers.** The board, session, rails, views and git calls the wire has (SRV-024), for the Mac's own projects, answered by the Mac's core as its own windows are. That includes `watch`, `session:open`, `session:close`, `session:chat` and the queue's calls, and the events SRV-026 sends. It also answers `needs:list` and `capture:guess` (§4).
- **MOB-038** **Voice, on the Mac only.** `voice:transcribe { audio, mimeType, projectId? }` is the app's own call today (SRV-025), and the wire leaves it out. `audio` is the recording in standard base64, and the answer is a `TranscribeResult`. The Mac's listener answers it, transcribing with the Mac's key (VOICE-011) whichever machine the words are for, and answers VOICE-011's error when there's no key. A `projectId` naming one of the Mac's own projects hints the words with its names (VOICE-012); any other gets no hints. A server doesn't answer it: it has no key.
- **MOB-039** **What it refuses.** The calls only a server answers: `accounts:*`, `members:*`, `setup:*`, `github:*`, `server:*` and `updates:*`, with `Not available on a Mac`. So are the rest of the server's own (`devices:*`, `audit:list`, `projects:add-github`: a Mac's phones are removed in Settings → Phones, MOB-056), and the app's other calls the wire leaves out.
- **MOB-040** **Not the Mac's server projects.** A call about a project the Mac links from a server (`server` set, SRV-161) is refused: `<project> is on <server>. Your phone reaches it there.` The phone reaches that server directly.
- **MOB-041** **Its hello** says `kind: "mac"` and the Mac's computer name, with `needsSetup: false`, `calls: false`, and `features` for what it answers, as a server's do (SRV-222): `rails`, `coordinators`, `rail-setup` and `attachments`, but not `pairing`, since it makes no codes for anyone (MOB-028). A server leaves `kind` out, which reads as `server`.
- **MOB-042** **A local board has no presence and no call.** The Mac's boards send no presence (SRV-180) and have no call (SRV-187), so the phone shows neither there.
- **MOB-043** **⌘Z.** Changes from the phone don't join the Mac's ⌘Z history (09 BOARD-191…BOARD-195), just as a server member's don't. The Mac's board shows them as they land.
- **MOB-044** **Nobody else.** On the Mac's own board the phone is the Mac's user: a local board records no `createdBy` and no prompt's sender, so nothing marks what came from the phone.
- **MOB-045** **Asleep.** While the Mac sleeps, its listener is gone, and the phone shows that Mac's projects read-only (MOB-111). Nothing keeps the Mac awake for the phone.
- **MOB-046** **Removed means gone.** Removing a phone (MOB-056) forgets its token and closes its sockets at once.
- **MOB-047** **In app.log** (PLAT-142): `[phones] listening on <address>:7421`, `[phones] stopped listening`, `[phones] <name> paired`, `[phones] <name> removed`, and `[phones] refused <address>: <why>` (not the same Tailscale user, an unknown token, a code that's used or expired). No line holds a token or a code.
- **MOB-048** **Tests only.** A debug build may bind loopback, so tests and the driver can reach the listener without Tailscale, and may skip the whois check there: the app listens on `NODUS_PHONES_BIND` (a loopback address, port 0 for any) when a debug build is given one. A release build never does either.

## 3 · Settings → Phones

- **MOB-050** **The section.** `Phones` (lucide `smartphone`) comes after `Servers` in Settings (UI-117), so Servers is no longer the last section (UI-315).
  Until the iPhone app ships, a release build leaves `Phones` out of Settings and doesn't start answering phones, so it never listens, unless it's launched with `NODUS_PHONES=1`; a debug build always has it.
- **MOB-051** **Pair a phone.** A row `Pair a phone` / `Use your phone’s camera. Nodus on your phone opens with the code.` with `Pair a Phone…`. It shows the QR (MOB-058) in the section itself, in place of the row, with `Scan it with your phone’s camera. It pairs with this Mac and your <n> servers.` (`your server` for one, `It pairs with this Mac.` with none), and `Done`. Showing it makes the Mac's code and asks each server for one (MOB-021), all at once, and starts the listener (MOB-032). `Making a code…` holds the QR's place meanwhile. Without the Mac (MOB-057) it says `It pairs with your <n> servers.`; when no machine gave a code, there's no QR, only `There’s nothing to pair with yet.`, the servers' lines (MOB-052) and `Try Again`. `Done`, leaving the section and closing Settings each take the QR down.
- **MOB-052** **Servers in the QR.** Each server the Mac is signed in to with a device token, connected, and saying `pairing` gives a code. Any other is left out, and a line under the QR names it: `<name> isn’t in this code: <why>` (`it’s offline`, `it needs an update`, `it runs a newer Nodus than this Mac`, or the server's error).
- **MOB-053** **Expiry.** The codes last 10 minutes. After that the QR is replaced by `This code has expired.` with `Show a New Code`. Each code works once, so after a phone pairs, `Pair Another Phone` makes new codes.
- **MOB-054** **Just paired.** When a phone redeems the Mac's code, the QR gives way to `<name> just paired.` with `Remove`, so a phone that isn't yours, from a photographed QR, goes at once, without asking (`<name> was removed.`), and `Pair Another Phone`.
- **MOB-055** **Paired phones.** A group `Paired phones`, oldest first: each phone's name and platform over `Connected now` or `Last seen <time ago>` (CARD-041's wording), with `Remove`. With none: `No phones yet.`
- **MOB-056** **Remove** asks in its row, `Remove <name>? It can’t reach this Mac any more.`, then revokes it (MOB-046). It changes nothing on the servers, which list the phone with its other devices (MOB-025).
- **MOB-057** **No Tailscale.** While Tailscale isn't running on the Mac, the section says `Tailscale isn’t running on this Mac. Your phone can still reach your servers.` The QR then carries the servers only (`mac` null, MOB-011).
- **MOB-058** **The QR's look.** Black on white in both themes, since a QR has to be dark on light to scan, 200px square with its quiet zone, on a white tile with corners of 12px. The rest is UI-117's look.
- **MOB-059** **What's new** (06 UPD-098) gets a slide for the release this comes in: Settings → Phones, light and dark.

## 4 · New calls, answered by servers and by the Mac

- **MOB-060** **`needs:list {}`** answers `[{ kind, projectId, projectName, sessionId?, ticketId?, viewId?, title, since }]`, what needs the asker on every project the machine answers for: every project on a server, the Mac's own on a Mac. `since` is when it began needing them, in ms since the epoch.
- **MOB-061** **`kind`** is one of:
  - `waiting`: a Claude session whose status is `waiting` (02): a permission ask, a question or a picker;
  - `form`: an `ask` form or a `show_page` page that a session put up and nobody has answered;
  - `ticket`: a ticket whose status is `needsYou` (23);
  - `view`: a view whose brain waits on the user (04 VIEW-158).
- **MOB-062** **`waiting`** comes from the session's status. Its `title` is the card's title, and `since` is when it began waiting.
- **MOB-063** **`form`.** The board's MCP tools are the core's, so the core keeps each `ask` and `show_page` call that worked, from when it's made until its `<nodus-answers>` envelope reaches Claude as a prompt (its `UserPromptSubmit` hook), or until its session leaves the board (removed or archived), or a page's view does. The envelope names what it answers (CHAT-007): a page by its view's id, which `show_page` answers with, and a form by its tool call's id, which Claude Code gives each MCP call in `_meta["claudecode/toolUseId"]`. A form whose call wasn't named is answered by an envelope from its session with its title. Its `title` is the form's, or the page's view's. A session's oldest form is the one listed, with `viewId` for a page. They're kept while the machine runs, and a restart forgets them.
- **MOB-064** **`ticket`.** Its `title` is the ticket's label and title, as the board shows them (`T-41 Export`), `since` is the ticket's own (23), and `sessionId` is the last session that worked on it, if any.
- **MOB-065** **`view`.** Its `title` is the view's, `since` is when its brain began waiting, and `sessionId` is its brain's, whose terminal the question is in (VIEW-092).
- **MOB-066** **Once each.** A session is listed once: as `waiting` while it waits, else as `form`. Only Claude cards on the board count: terminals, archived cards and sessions kept off the board (26 ASK-050, a doc's Claude, 24 DOC-083) don't, and a view's brain counts only as its view. An action run with a question counts, as the Dock badge counts it (HOST-214).
- **MOB-067** **Whose.** On a server, a session's `waiting` and `form` rows are for the member who started it (`createdBy`), as "Needs attention" is (SRV-185). A session nobody started (a rail's, the coordinator's, SRV-228, SRV-242), and every ticket and view, is every member's. The dev token sees everything. On a Mac, everything is the Mac's user's.
- **MOB-068** **Order.** The list is in `since` order, oldest first.
- **MOB-069** **`ev:needs { needs }`** carries the whole list again whenever it changes. It goes to every connection that may call `needs:list` (not a setup token's, SRV-060), as `projects-changed` does (SRV-026), each with its own list, and only when that list changed. The Mac app doesn't pass on a server's `ev:needs` as its own: the phone asks each server itself. What changes without an event (a card archived in the Mac's window, a project renamed) shows within 10 seconds.
- **MOB-070** **Older machines.** A machine that doesn't know `needs:list` (a server from before) adds nothing to the list, and its group on the home screen says `<name> needs an update to show what needs you.`
- **MOB-071** **`capture:guess { text, projects: [{ id, name, machine }], defaultProjectId? }`** answers `{ projectId?, why }`. It runs floating capture's guess (07 CAP-068…CAP-075: Haiku, outside any repository, 30 s at most) on the machine asked, over the projects the phone sends, from every machine it has. `machine` names each project's machine, so two projects of the same name can be told apart. `defaultProjectId` is the chip's project, the prompt's default (CAP-075), so a line that names no project stays where it was. Each ask runs on its own: a phone's guess never stops another's, as the panel's do (CAP-074).
- **MOB-072** **What the guess reads.** CAP-075's prompt, with the projects the phone sent and nothing else: no sessions, no screen lines. Each project's line names its machine as a server project's names its server (` (on the server <machine>)`, CAP-178). On a server it runs through the host as `nodus-run` with an account from the pool, as a ticket's draft does (SRV-232).
- **MOB-073** **No guess.** With no answer (it failed, no `claude`, 30 s), it answers `{ why }` with no `projectId`, and the phone keeps the project it had (MOB-161). `why` is then `Claude couldn’t say where it goes.`, or `Claude Code isn’t installed on this machine.` A project Claude names that isn't in the list is the default, as on the Mac (CAP-080), and with no default it's no guess.
- **MOB-074** **The calls the phone makes.** Besides these, only calls the wire already has (SRV-024): `projects:list`, `projects:stats`, `watch`, `board:load`, the `board:save-*`, `board:remove-*`, `board:add-ink` and `board:remove-ink` calls (iPad only), `session:create` (with `board:save-note` for one line's note, MOB-164), `session:open`, `session:resize`, `session:close`, `session:write`, `session:send`, `session:chat`, `session:queue`, `session:set-queue`, `session:enqueue`, `rails:retry`, `rails:mark-done`, `views:call` for a page's bridge, `devices:list` and `devices:revoke`, `capture:guess` (MOB-071), and `voice:transcribe` on a Mac (MOB-038).
- **MOB-075** **The phone never resizes a session's terminal.** `session:open` took `cols` and `rows`, and had no way to keep the terminal's size. It gains one: with `cols` and `rows` left out, the session's terminal keeps the size it has, which the connection is told first (`ev:pty-size`), and the connection has no size of its own, so its typing leaves the terminal as it is, as typing from a connection without the session open does (SRV-144). A session that isn't running isn't started by it: the answer has nothing to replay and `live` false, and the session's output comes once someone starts it. The phone always opens sessions that way.
- **MOB-076** **It follows the size.** The phone takes `ev:pty-size` (SRV-144) as its screen's size, and never says a size back: with none of its own, its typing never changes the terminal's size, and nobody's terminal reflows. A Mac says a size when the phone opens a session, but not when its own window resizes one of its sessions (`ev:pty-size` is a server socket's), so on a Mac the phone's screen keeps the size it opened at until it opens the session again.
- **MOB-077** **Typing.** The phone writes keys (`session:write`) only into a session it has open, and closes it (`session:close`) when it leaves the chat.
- **MOB-078** **The wire's version.** `PROTOCOL` stays 2 (SRV-027). An app from before ignores `ev:needs` as it ignores any event it doesn't know, and new calls fail on a machine that doesn't know them, which MOB-070 handles.

## 5 · The phone

### The app

- **MOB-100** **One app** for iPhone and iPad, iOS 18 or later, bundle id `dev.saleem.nodus.ios`, named Nodus. It follows the system's light or dark appearance.
- **MOB-101** **Connections.** The phone keeps one connection to each paired machine (`Machine`, MOB-190) while the app is in front. It retries as the Mac app does (SRV-028: after 1, 2, 4… seconds, at most every 30). In the background it closes them, except to a machine whose call it's in (MOB-250). Back in front, it connects again, `watch`es every project it lists, and asks for everything on screen again.
- **MOB-102** **Snapshots.** For each machine, the phone keeps what it last read, on disk in its own container (`Snapshots/` beside `machines.json`), written each time the machine answers: its hello, projects and counts, what needs you there (MOB-103), and the boards the phone read (MOB-109, MOB-116). The slices that read rails and chats add those. A machine it can't reach opens from it (MOB-112), from the moment the app starts.

### What needs you

- **MOB-103** **Home is What needs you:** one list across every machine, from each machine's `needs:list`, kept live by `ev:needs`, longest waiting first.
- **MOB-104** **A row** shows the project (its colour's dot and its name), the card's or thing's title, the reason (MOB-105), and how long it's waited (`4m`, `2h`, `Yesterday`).
- **MOB-105** **Reasons:** `Waiting on you` (`waiting`), `A form to fill in` or `A page to answer` (`form`), `Needs you` (`ticket`, with its `T-` number in the title), `Its Claude needs you` (`view`).
- **MOB-106** **Tapping a row** opens: for `waiting`, the session's chat with the `Claude needs you` sheet up (MOB-144); for `form`, the chat scrolled to the form; for `ticket`, the ticket's session; for `view`, the view's page full screen (MOB-142), and its brain's chat from there.
- **MOB-107** **A ticket's row** swipes to `Retry` and `Mark done` (MOB-183).
- **MOB-108** **Nothing.** An empty list says `Nothing needs you.` beside the sparkle, still.
- **MOB-109** **Working now.** Under the list: a row per Claude session working on any machine, with its project's colour and name, its title, Claude's last line, and how long its turn has run. It's read from `board:load` of each project whose `projects:stats` says something works, and kept up by the status events. No call says when a turn began, so the phone counts from when it saw the session start working (`ev:status`); a turn already under way when the phone first looked shows no time. A session counts as the project's counts count it: a rail's too, but a view's brain is its view's.
- **MOB-110** **Projects by machine.** Then a group per machine, named, with `Mac` or `Server`: each project's colour, name and `<n> working · <n> waiting` from `projects:stats`, in the order the Mac's grid has them: the most recently opened first, then the newest. Archived projects aren't listed. Tapping one opens it (MOB-115).
- **MOB-111** **Away.** A machine that can't be reached shows `Asleep · last seen 14:02` for a Mac and `Can’t be reached · last seen 14:02` for a server beside its name, and its rows in What needs you and Working now stay as they last were, dimmed. The time is the locale's short time today, `Yesterday 14:02`, or the day and month before that (`3 Dec 14:02`). It was last seen when it last connected or answered, or the moment its connection went. A machine that turned this phone's token down isn't away: it says `It turned this phone down. Pair it again.` While no machine can be reached, the list ends with MOB-017's `Turn on Tailscale on this phone`.
- **MOB-112** **Read-only.** While its machine isn't connected, a project, and later its sessions and boards, opens from the snapshot (MOB-102) under a bar, `Read-only · last seen 14:02`, as a server's board does on the Mac (SRV-028). Nothing that changes anything is offered there: the composer, the queue's buttons, `Retry`, `Mark done`, the iPad's tools.
- **MOB-113** **The count.** The home title says how many rows there are (`What needs you · 3`) while the app is open. There's no push and no badge on the app's icon: with no push it would go stale.
- **MOB-114** **+** (top right) starts something in one line (MOB-160). On an iPad, + and the gear sit over the detail, where the top right is in either orientation.

### A project

- **MOB-115** **A project** has three tabs: `Sessions`, `Rails` and `Board`. Its title is the project's name, with its machine under it.
- **MOB-116** **Sessions:** the project's Claude cards, not archived, most recently active first, each with its status dot (working, waiting or done, as the board's, CARD-011), its title and its last line. Tapping one opens its chat. Terminal cards aren't listed (MOB-187).
- **MOB-117** **Pulling down** on any list connects again to its machine at once and asks again.

### A session

- **MOB-120** **The chat** is the Mac's (16): the user's bubbles (CHAT-005, CHAT-037), Claude's words in Markdown (CHAT-009), tool calls on cards (CHAT-038), notices (CHAT-039), answers cards (CHAT-007) and error rows (CHAT-016, CHAT-053). Its rows come from `session:chat` (SRV-166) through `ChatReader` (MOB-190), which turns the transcript into the Mac's `ChatEntry` rows and says what each of the user's messages shows, by the Mac's rules: the words without a mention's or an attachment's context (CHAT-062, CHAT-069), what it carried by name, and what the board told a coordinator as quiet rows (COORD-052). A session opens from its row in Sessions (MOB-116), What needs you or Working now: beside the list on an iPad, and over its project on an iPhone, so Back goes to the project. Until S13, a form, a chart, a page or a consultation is a card with its title and how it stands (a page's as CHAT-028 words it); fenced code is plain.
- **MOB-121** **Reading** follows SRV-166's pace: every 250 ms while the session runs, every 2 s while it doesn't.
- **MOB-122** **Scrolling.** The list follows the newest row while it's at the bottom and stays put while you read further up. Scrolled up, a round button takes it back to the newest row (CHAT-036). The chat opens at the newest 60 entries of what its machine read, which is the transcript's last 16 MiB, as on the Mac (CHAT-002). At the top, `Load earlier` shows 60 more of those, and the rows you were reading stay where they were.
- **MOB-123** **Light motion.** New rows fade and rise into place over 200 ms; nothing springs or pops (CHAT-040's motion isn't the phone's). With Reduce Motion, they just appear.
- **MOB-124** **While Claude works,** under the last row: the dots, what Claude is doing, and the turn's time when the phone saw the turn start (CHAT-019, MOB-109). While it waits on the user, a red dot and `Claude needs you`.
- **MOB-125** **The composer** has the field, the mic (MOB-129) and Send. On iPhone the keyboard's return is a new line, and Send sends. With a hardware keyboard, Return sends and ⇧Return is a new line (CHAT-020). Its placeholder says what Send will do, as CHAT-020's does: `Message Claude…`, `Queue a message for when Claude is done…`, or `Message Claude to resume this session…`. A drag down the chat, or a tap on it, puts the keyboard away.
- **MOB-126** **Sending.** While Claude is idle, the words go with `session:send` (CHAT-022). While it works or waits on the user, they're queued with `session:enqueue` (CHAT-021, SRV-167). A session that isn't running resumes with them (CHAT-022). Words that don't go come back to an empty field, and a line over it says why.
- **MOB-127** **The queue** sits above the composer, numbered, from `session:queue` and kept by `queue` events, each prompt on one line as the Mac's queue shows it: what was typed, then what it carries (CHAT-062, CHAT-071). Its head says `Queued · <n>` and `sent one at a time, as each turn ends`. Each prompt has `Send now` while Claude works (CHAT-049); with Claude idle and prompts left, the head says `Claude stopped before its turn ended` and the first has it (CHAT-023). Then `Edit` (back into the field, after any words there, and out of the queue) and `Remove`, both through `session:set-queue`. `Send now` takes the prompt out of the queue and sends it with `session:send`; while Claude works it shows in the box as sent, `Sent · at Claude’s next step`, until the chat has it, and goes when the session stops (CHAT-052).
- **MOB-128** **Stop.** While Claude works and the field is empty, Send is a stop button, which sends Esc into the terminal (`session:write`), as Esc does on the Mac (CHAT-020). Words typed meanwhile turn it back into Send, which queues them.
- **MOB-129** **The mic** sits between the field and Send, Send's size. A tap records AAC (mono, 16 kHz) in an m4a; a tap again sends it to a Mac's `voice:transcribe` (MOB-038) as `audio/mp4`, whichever machine the session is on: the session's own machine when it's a Mac, else a paired Mac the phone can reach. The session's `projectId` goes with it only when that Mac is the session's, as only the Mac's own projects hint the words (VOICE-012). The words go into the field at the caret, or in place of what's selected, with a space between them and the words either side where there's none and none before punctuation, and the caret goes after them (CHAT-030). While it records, the mic is red with the level around it; while the Mac turns it into words, it spins. With a hardware keyboard, Esc cancels a recording (VOICE-041), and so does leaving the chat.
- **MOB-130** **When the mic can't,** a line over the field says so, and nothing is recorded or put in. With no Mac paired or reachable: `Voice goes through your Mac, and it can’t be reached.` With no key on the Mac, VOICE-011's words (`Add an xAI API key in Settings to speak prompts.`). With the microphone not allowed: `Allow the microphone for Nodus in Settings.` with `Open Settings`. The line goes at the mic's next tap.
- **MOB-131** **Continue.** A passing error row that's the chat's last, with Claude idle, has `Continue`, which sends `Continue.` (CHAT-053).
- **MOB-132** **Read-only chat.** On an away machine (MOB-112) the chat opens as it last was, with no composer, and the bar says why. The snapshot keeps the newest 60 entries of the 20 chats opened most recently (MOB-102); `Load earlier` waits for the machine.

### Answering Claude

- **MOB-140** **Forms** (`ask`, CHAT-010) are native controls in the chat, one per question, as the Mac's form asks it. Submitting sends the answers as a `<nodus-answers>` envelope (`Answers::to_message`, CHAT-027), sent or queued as MOB-126 says. An answered form shows as answered (CHAT-007).
- **MOB-141** **Visuals** (`show_visual`, CHAT-010) are native: stats, tables, and charts in Swift Charts.
- **MOB-142** **Pages.** A page card (CHAT-028) shows the page's title and its state. Tapping it opens the page full screen in a web view, loaded through `nodus-page://` (MOB-194). A view's tile on the board opens the same way.
- **MOB-143** **`nodus.submit`** works in that web view. Like the page's other bridge calls, it goes to the page's machine as `views:call` (its `submit`), and the machine sends the answers to the session that put the page up, as an answers envelope `to` the view's id, sent or queued (CHAT-031).
- **MOB-144** **Claude's dialogs.** While Claude shows a dialog in its terminal (CHAT-033's rule), a `Claude needs you` sheet comes up over the chat: the question from the terminal's screen, its options as buttons, and `Show terminal` behind them.
- **MOB-145** **Reading the dialog.** While a running session's chat is open, the phone opens the session (MOB-075) and feeds its stream into a terminal with no screen of its own (`Screen`, MOB-190), at the session's own size; it opens it again when the machine connects again, and when the session starts running. CHAT-033's rule moves into `nodus-terminal` (`dialog`), where both apps use it, together with reading the dialog: what it asks, from the rule that opens it; its options (`❯ 1. Yes`, `2. Yes, and don’t ask again for …`, `3. No`), each with the lines set in under it; and its foot. A `❯` above the dialog's rule is the user's own prompt, never an option.
- **MOB-146** **An option's button** sends the keys that pick it: its number where the dialog numbers its options, which picks it at once, else ↓ or ↑ to it from the one `❯` is at, and Return. The keys come from the dialog as it shows when the button is pressed, found by the option's words: one that no longer shows sends nothing and says `Claude’s question changed. Have another look.` A dialog that says `Esc to cancel` also has `Cancel`, which sends Esc.
- **MOB-147** **Show terminal** shows the screen read-only, in the monospaced font at the session's own columns, scaled to the sheet's width. There's no keyboard.
- **MOB-148** **A dialog with no options read** shows the screen's last lines, with `Return` and `Esc` as its buttons.
- **MOB-149** **The sheet follows the screen.** It changes when the dialog does and goes when the dialog leaves the screen. Closed by hand, it comes back on the session's row and in the chat's header as `Claude needs you`. While a dialog shows, words that would be typed in at Claude's prompt (a message, a form's answers) wait in the composer with `Claude is asking something. Answer it first.`, as on the Mac (CHAT-033); what would be queued is queued, and no queued prompt has `Send now` or an error row `Continue`.

### One line

- **MOB-160** **+** opens a sheet with a field, a mic (MOB-129) and a chip under them: `Starts in ‹project› · Change`.
- **MOB-161** **The chip** starts on the project you last started something in, while a machine still lists it, else on the first project listed on a machine the phone can reach. Once the words stop changing for a second, the phone asks for a guess (MOB-071) over the projects of every machine it can reach, with the chip's project as the default, and the chip takes the guessed project, with its `why` as the chip's hint. A guess for words that have changed since is dropped, and one with no project leaves the chip as it was. Picking a project yourself stops the guessing until the next line is sent.
- **MOB-162** **Who guesses.** The paired Mac when it can be reached, else the first server that answers. A machine that fails the call (one from before it, MOB-070) is passed over for the next.
- **MOB-163** **Change** lists the projects by machine (MOB-110); an away machine's are greyed out.
- **MOB-164** **Send** starts a session on the project's machine with `session:create`, as floating capture does for a server project (07 CAP-126, CAP-179): the words as its first prompt (trimmed, at most 20 000 characters), expanded, in auto mode, at the spot capture would pick on that board (`nodus_board::spot`: the board as `board:load` gives it, a 720 × 750 card, no saved view, so right of the right-most card), with the words stuck on the card as a yellow note (`board:save-note`; a note the machine doesn't keep doesn't undo the session). `Machine::start` in `nodus-mobile` does it. Then the sheet closes, the board is read again, and the new card's chat opens: beside the list on an iPad, over its project on an iPhone. A Return from a hardware keyboard sends too (MOB-212).
- **MOB-165** **When it can't start,** the sheet stays with the words and the machine's error under them. An empty line sends nothing (`Type something first`), and Send is off while the chip's machine can't be reached.
- **MOB-166** **The words are kept** while the sheet is closed without sending, until they're sent.

### Rails at a glance

- **MOB-180** **Rails.** Each rail of the project shows its name and its counts (`2 waiting · 1 working · 1 needs you · 4 done`), then its tickets in needs order (23), each with its `T-` number, title and status.
- **MOB-181** **Its footer** says what the Mac's does: paused, at the limit, waiting for the host (23 RAIL-025).
- **MOB-182** **Tapping a ticket** opens its session's chat. One with no session yet says `It hasn’t started yet.`
- **MOB-183** **A ticket that needs you** has `Retry` (`rails:retry`) and `Mark done` (`rails:mark-done`). `Mark done` asks first: `Mark T-<n> done? Its rail moves on.`
- **MOB-184** **Live.** `board-changed` loads the rails again (SRV-186, SRV-221).
- **MOB-185** **No rails.** A server that doesn't say `rails` (SRV-222) shows `This server has no rails yet.`; a project with none shows `No rails on this board.`

### What the phone doesn't do

- **MOB-186** **No push.** The phone sees changes only while it's open, reconnects when it comes back to the front, and shows the last snapshot until then (MOB-101, MOB-113). Push is an idea of its own, later.
- **MOB-187** **No previews and no terminals.** There's no `Open preview` (SRV-127), no terminal cards (MOB-116), and no typing into a terminal beyond a dialog's options (MOB-146).
- **MOB-188** **No keep-awake.** Nothing keeps the Mac awake for the phone. While it sleeps, its projects are read-only on the phone (MOB-045).

### How the app is built

- **MOB-190** **`crates/nodus-mobile`** is a UniFFI library (`staticlib`) over the client crates:
  - `Machine`: connect with proof (SRV-030), reconnect, `call(name, argsJson) -> json`, and a listener for events and presence;
  - `ChatReader`: `session:chat` chunks through `nodus-transcripts`, out as `ChatEntry` JSON;
  - `Screen`: a terminal stream into a headless `nodus-terminal`, out as the dialog, its options and the keys to send;
  - `CallLink`: Opus and the call socket, with UDP (SRV-194…SRV-199). Audio itself stays in Swift.
  Anything in the client crates that can't build for iOS (file watching in `nodus-transcripts`, say) goes behind a feature.
- **MOB-191** **`apps/ios/scripts/build-rust.sh`** builds it for `aarch64-apple-ios` and `aarch64-apple-ios-sim`, makes `NodusCore.xcframework`, and runs `uniffi-bindgen` for the Swift bindings. Both are git-ignored, and a second run with nothing changed is near instant.
- **MOB-192** **`apps/ios/NodusKit`** is a Swift package that wraps the bindings and holds Codable models for the domain's JSON. A Rust test writes fixtures from real `nodus_domain` values, and Swift tests decode them, so any drift between the two fails a test.
- **MOB-193** **`apps/ios/Nodus.xcodeproj`** uses folder-synchronized groups, so adding a file never touches the project file. Its targets: `Nodus` (the app), `NodusTests`, and `NodusUITests` (flows and screenshots against the fake machine). `build-rust.sh` runs before every build, from the scheme's pre-build action, since NodusKit compiles before the app's own phases. If it fails, the build fails with cargo's errors. The app's first build phase runs it again, for a build that doesn't go through the scheme. A Debug build makes the Rust core with `--debug`.
- **MOB-194** **Web content.** Pages and pictures load through a `WKURLSchemeHandler` for `nodus-page://`, which fetches them with the Rust client from the page's machine (`/api/files/<id>`, a view's page). A view's page comes with the board's theme.css and its bridge already in it (VIEW-022). The bridge talks to its parent frame, so, as on the Mac, the web view's own document is a shell that holds the page in a sandboxed frame and relays its calls. The Rust sockets don't go through App Transport Security, so the app needs no `NSAllowsArbitraryLoads`.
- **MOB-195** **The look.** The board's theme tokens (`crates/nodus-views/src/page/theme.css`, `crates/nodus-ui/src/theme/tokens.rs`) become SwiftUI colours for light and dark, with Claude's sparkle as its mark. A project's colour is the front of its folder on the Mac (`crates/nodus-ui/src/components/folder_icon.rs`). NodusTests read the three files and check every colour against them, so a change on the Mac that the app doesn't follow fails. Colour shows only where it means something.
- **MOB-196** **Debug builds** take `-NodusDevMachine <url> -NodusDevToken <token>` at launch and connect to that machine with no pairing. The token is `dev` when it's left out. `-NodusDevMachine` can come more than once, for a Mac and a server at once, each with the one token. They also take `-NodusAppearance light|dark` over the system's appearance, which the UI tests' screenshots use, `-NodusForgetMachines`, which forgets every paired machine, token and snapshot before the app starts, so each UI test starts from nothing, and `-NodusCannedMic [denied]`, with which the mic records half a second of silence as an m4a, with no microphone, or stands for a microphone that isn't allowed (MOB-129, MOB-130).
- **MOB-197** **The fake machine.** `cargo run -p nodus-mobile --example fake-machine -- --fixtures <dir>` serves canned answers, events and chat chunks on `127.0.0.1:7420` with token `dev`, and records the calls it gets, for tests: in a file, and by the machine that had them (`GET /fake/calls`, one JSON line each), so a test on a spare reads only its own. Its fixtures are in `apps/ios/Fixtures/`, written by a Rust test from real domain values. It pairs as a Mac does: `GET /fake/pair-link` gives a link with a fresh code (`apps/ios/scripts/fake-machine.sh link`), and `POST /api/pair/redeem` a token it takes from then on. `POST /fake/spare` starts another on a free port, for a test to stop with `POST /fake/stop`. Its fixtures have states, each in `states/<state>/`, whose files stand in for the fixtures' own: `none` (nothing needs you, nothing works), `many` (more than a screen holds), `box` (a server of its own), `nokey` (a Mac with no key to transcribe with, MOB-130) and `dialog` (s-1's Claude asks in its terminal to run a command, MOB-144). It answers from one at a time: `--state`, a spare's `?state=`, or `POST /fake/state?name=`, which also sends every open socket the state's events, as a machine would say the change. What the phone sends a session lands as it would on a Mac (S12): it keeps each session's queue (`session:queue`, `session:enqueue`, `session:set-queue`, at first as the state's `queue` events have it) and turn (`session:send` starts one, `working`; Esc in a `session:write` ends it, `done` but still running), tells every open socket with `queue` and `status` events, and answers `board:load` and a socket that opens later with them. A new state forgets them. A call with a `projectId` answers that project's file first (`answers/board/load/<projectId>.json`). It serves a view's page from `files/<id>.html` (`GET /api/files/<id>`, behind the token's proof), and keeps a page's `views:call` `submit` for the test to read (S13). A session with a screen (`screens/<sessionId>.ansi`, recorded at 100 × 30) opens as a machine sends it: its size, then the answer with half the screen as its replay, then the rest as `pty-data`; keys written into its dialog answer it, clearing the screen to Claude's next lines (S14). One line (S15): `capture:guess` picks the first project the phone sent whose name the line has (`It names Website.`), else none; `session:create` makes a card at the spot asked, its title the prompt's first line, on its project's `board:load` from then on, with Claude working and a chat of the prompt, and fails for a prompt with `CANT-START` in it, in the machine's words; `board:save-note` answers null. With `--live-times` the fixtures' times are moved to now, so a need from 12 minutes before the fixtures' moment has waited 12 minutes; a spare's are now as it starts. The scheme's test action starts one for the UI tests (`apps/ios/scripts/fake-machine.sh`) on a free port, shared by every simulator in the run, and the tests read its address from `target/nodus-mobile/fake-machine/url`.
- **MOB-198** **CI.** A job in `.github/workflows/` builds the app and runs its tests on a simulator, only when `apps/ios/**`, `crates/nodus-mobile/**` or the Mac's theme files MOB-195's colours are checked against change. It uploads the UI tests' screenshots.
- **MOB-199** **TestFlight.** `.github/workflows/ios-testflight.yml`, started by hand, archives the app and uploads it with App Store Connect API key auth (secrets `ASC_KEY_ID`, `ASC_ISSUER_ID`, `ASC_KEY_P8`). The archive isn't signed; the upload signs it for the Mac app's team (`APPLE_TEAM_ID`) with a cloud-managed distribution certificate. Each build's number is its run's number. The App ID and the app record for `dev.saleem.nodus.ios`, the key and the secrets are set up by hand (`apps/ios/README.md`). The app's icon is the Mac's, full bleed (`apps/ios/AppIcon.svg`). App Store review isn't part of this.

## 6 · The board

- **MOB-200** **The Board tab** is a native canvas (SwiftUI's `Canvas` with overlays) drawn from `board:load`. It pans with a drag, zooms with a pinch, and `Fit` shows everything. On iPhone it's read-only.
- **MOB-201** **It opens** fitted to what's on it, within the Mac's zoom range. The viewport isn't saved or sent (SRV-164).
- **MOB-202** **It draws:**
  - cards: status dot, title and last line;
  - notes, shapes, links, frames and pictures;
  - rails as lanes, with their tickets;
  - ink;
  - views as tiles: their glyph and title;
  - others' presence (MOB-205).
- **MOB-203** **Everything else** on the board (docs, goals, scheduled actions' tiles, consultants, the coordinator) is a plain tile with its glyph and title in its place, so nothing is missing from where it is.
- **MOB-204** **What it doesn't draw:** motion and Claude's signature (15), glows (BOARD-196), the archive stack, the agent deck, terminals' screens, live view pages, the ring, bubbles and selection asks (26). It's a plain board with no motion parity.
- **MOB-205** **Presence.** On a server's board, the others' pointers with their logins (SRV-180, BOARD-180), and their avatars at the top (SRV-181).
- **MOB-206** **The phone's own presence.** While a server's board is open, the phone sends `{ presence: { project, cursor: null, viewport } }` at SRV-180's pace, so others see it on the board with no pointer, and a call's roster knows its board (SRV-192).
- **MOB-207** **Tapping** a card opens its chat, a view's tile its page full screen (MOB-142), and a ticket its session (MOB-182). On iPad the first tap selects, and a tap on what's selected opens it (MOB-221).
- **MOB-208** **Live.** `board-changed` loads the board again (SRV-186), and status events change the cards' dots.
- **MOB-209** **One layout.** Layout maths the phone needs that lives in `nodus-ui` today (rails' lanes, say) moves into `nodus-board`, so the two apps draw the same board the same way. Fixtures from Rust check the phone's drawing (MOB-192).

### iPad

- **MOB-210** **The same app.** A `NavigationSplitView`: What needs you and the machines with their projects, then the list (What needs you with Working now, or a project's tabs), then the chat. What needs you is picked at first. The Board tab fills the detail area. In portrait an iPad tucks the sidebar behind its button, as Mail does, so the gear and + sit over the detail (MOB-114), and with no machine yet the list says so, with Scan and Paste Link (MOB-010).
- **MOB-211** **Any size.** Both orientations, split view and Stage Manager. Too narrow, it stacks as the iPhone does.
- **MOB-212** **A hardware keyboard** works in the composer as MOB-125 says, and Esc stops Claude while it works.
- **MOB-213** **Changes.** On iPad you can change the board (MOB-220…). Everything works with a finger. Pencil is an extra, never a requirement.

### Changing the board on iPad

- **MOB-220** **Two fingers always move the board.** A pinch zooms and a two-finger drag pans, whatever tool is picked.
- **MOB-221** **Tap selects** a thing, with the Mac's selection ring. A tap on empty board clears it. Tapping a selected card, view or ticket opens it (MOB-207).
- **MOB-222** **Drag moves.** A finger dragging a thing moves it (with what's selected with it). A finger dragging empty board pans.
- **MOB-223** **Handles resize.** A selected note, shape, frame, picture, card or view has corner handles. Dragging one resizes it, within the Mac's limits.
- **MOB-224** **Long-press** on a thing opens a menu: `Open`, `Link from here` and `Delete`. `Delete` removes a note, shape, link, frame, picture or ink stroke, and archives a card.
- **MOB-225** **Links.** A selected thing shows its edge dots (14). Dragging from one draws a link to what it's dropped on; dropped on empty board, it makes none. `Link from here` draws one to the next thing tapped.
- **MOB-226** **The toolbar** is small, at the board's edge: `Pointer`, `Note`, `Shape` (the Mac's kinds), `Pen`, then `Undo`. `Note` and `Shape` add one where you tap next, at the Mac's default size.
- **MOB-227** **Words.** A new note or shape opens for typing with the keyboard. A double-tap on a note or shape types into it again.
- **MOB-228** **Each change** goes as the board's own calls, a patch per thing (SRV-184): `board:save-nodes`, `board:save-note`, `board:save-shapes`, `board:save-links`, `board:save-section` and the matching `board:remove-*`. The last write to each thing wins.
- **MOB-229** **Ink with a finger.** With `Pen` picked, one finger draws ink, and two still pan and zoom. Picking `Pointer` goes back.
- **MOB-230** **Pencil** always draws ink, with no tool to pick, while fingers keep moving things and the board. It's PencilKit's `PKCanvasView`, with fingers drawing only while `Pen` is picked.
- **MOB-231** **The eraser.** Pencil's double-tap or squeeze turns the eraser on or off. It removes whole strokes (`board:remove-ink`).
- **MOB-232** **Strokes** become the board's ink format (`InkStroke`), in the Mac's ink colours and one width, and go a stroke at a time with `board:add-ink`, as on a server's board (SRV-184).
- **MOB-233** **Undo** takes back the iPad's own last change, with the calls that put things as they were. It never takes back anyone else's, or the Mac's.
- **MOB-234** **What the iPad doesn't change:** a card's contents, rails and tickets (making, moving), frames' names, groups, colours and styles, views' pages.
- **MOB-235** **Never on a read-only board** (MOB-112), and never on iPhone.

## 7 · The call

- **MOB-240** **Server boards only.** A board has a call where its server's hello says `calls` (SRV-187). A Mac's boards have none (MOB-042).
- **MOB-241** **The call bar.** While a board's call has people in it (`ev:call`, SRV-192), a bar shows on that project's screens: who's in, and `Join`. Once you're in, it shows on every screen, with `Mute` and `Leave`.
- **MOB-242** **Join** opens the call socket (`GET /api/call`, proved first, SRV-030) and sends `{ join: { project } }` (SRV-189). Your member is in a call on one device, so joining from the phone takes you out on the Mac (`otherDevice`), and joining on the Mac takes the phone out, which says `You joined from another device.`
- **MOB-243** **Refused.** `This call is full: 8 people are in it` (SRV-191), or the server's other words, under the bar.
- **MOB-244** **Audio.** `AVAudioSession` in `.playAndRecord` with mode `.voiceChat`, for the voice-processing unit's echo cancelling, and `AVAudioEngine`. 20 ms Opus frames at 48 kHz mono, as the Mac's (VOICE-048), through `CallLink`.
- **MOB-245** **UDP first.** `CallLink` takes the server's UDP offer and falls back to the call socket as SRV-199 says. The bar shows nothing of which.
- **MOB-246** **Mute** stops sending audio, and the bar shows `You’re muted`. **Leave** sends `{ leave: {} }` and closes the call socket.
- **MOB-247** **Who's in:** each person's avatar and login, in the order they joined, dimmed while their board is another (SRV-192), with the mark for talking to Claude while their voice prompt records (UI-348).
- **MOB-248** **Prompting.** While the phone's mic records a voice prompt in a call, it sends no call audio and says `prompting` (SRV-189), as the Mac does (VOICE-047).
- **MOB-249** **Interruptions.** A phone call or Siri pauses the call's audio, and it comes back when they end. You stay in the call meanwhile.
- **MOB-250** **Locked.** The call keeps going with the phone locked or the app in the background (the `audio` background mode). Its machine's connection stays open while it does.
- **MOB-251** **Where it plays:** the speaker, or headphones when they're on; the system's route picker is in the bar.
- **MOB-252** **The microphone.** `Join` asks for it the first time. Not allowed, the bar says `Allow the microphone for Nodus in Settings.` with `Open Settings`, and you can still hear.

## Security

The phone adds two ways in. Each has its own defences.

- **The pairing QR.** A photographed QR is only good for 10 minutes and once per machine (MOB-012). The Mac shows which phone just paired, with `Remove` (MOB-054), and servers list the phone with its member's devices, where any member can revoke it (MOB-025). Redeeming is limited and audited (MOB-023, MOB-024), and the phone sends a token only to a machine that proves it keeps its hash (MOB-016).
- **The Mac's listener opens local sessions to the tailnet,** and those run Claude in auto mode. So it takes paired phones' tokens only (MOB-033), from the Mac's own Tailscale user only (MOB-034), on the Tailscale address only (MOB-031), refuses what only a server answers (MOB-039), and is off when no phone is paired and no QR is up (MOB-032).

On a server, a paired phone is one more device of a member (MOB-027), and 18 §13 holds as it is.

## Testing

- `crates/nodus-server/tests/auth.rs`: a code made with a device token and redeemed into a token that opens the socket; single use, expiry, the limit, revoke; the hello's `pairing` (MOB-021…MOB-026).
- The listener with a fake gate and a test core answering `board:load` over `nodus-wire`'s client; the Mac's gate with a paired fake device: a local project's board answered, `accounts:list` and a server project refused (MOB-030…MOB-040).
- `nodus-core`: each kind of need appearing and clearing, and a wire test where a waiting session shows and then clears (MOB-060…MOB-069); `capture:guess` with a stubbed guesser (MOB-071).
- `nodus-terminal`: the dialog rule and its options from a recorded permission prompt, and the Mac's chat tests still passing (MOB-145).
- `nodus-mobile`: `Machine` against the fake machine, `ChatReader` from a fixture transcript, `Screen`, and `CallLink` against `nodus-server`'s call test server.
- Swift: NodusKit decoding the Rust fixtures (MOB-192), and UI tests against the fake machine that record the calls it gets: pairing by `Paste link`, sending and the queue, the mic with a canned transcription, a form's envelope, a page's submit, a dialog's keys, a one-line start, `Retry`, the iPad's changes by finger and by Pencil, and joining, muting and leaving a call.
- Screenshots on iPhone (iOS 27.2 and 18.5) and iPad (iOS 27.2), light and dark, and the Mac's Settings → Phones through the harness (`NODUS_AUTOMATION`).

## Not in this spec

What the phone doesn't do is MOB-186…MOB-188. Nor is any of this here: attaching pictures or files from the phone; making rails, tickets, views or frames; Settings for servers (members, Claude accounts, GitHub) or the Mac; adding a server by its address, or signing in with GitHub, on the phone; pairing without a Mac; Settings → Phones on Windows; widgets, Live Activities, CallKit and the Apple Watch; Android; the App Store.
