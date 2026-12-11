# 30 · Edge builds

Built (T-243, T-244). For the person building Nodus: an **edge build** is a copy of Nodus built on this Mac from main, a few minutes after each change reaches it, and offered as an update (`Restart · 3 changes`). Nobody else ever sees it.

Why: a change on main used to reach this Mac only with the next release. Edge builds let its builder try main within minutes.

This spec was once part E of "Landing on main" (rails pushing their tickets to main themselves). Landing was taken out again (#226), because on Nodus's own board the Building rail's job text already pushes each ticket to main. Edge builds came back on their own, keeping their IDs.

Sources:
- `crates/nodus-core/src/edge.rs`: the edge builder, and `nodus.edge()`.
- `crates/nodus-updater/src/updater.rs`: `stage_local`, and `verify` for a local copy.
- `crates/nodus-domain/src/update.rs`: `UpdateState::Ready` with `edge`, `EdgeStatus`, `EdgeState`. `settings.rs`: `edgeBuilds`. `event.rs`: `Event::EdgeStatus`.
- `crates/nodus-store/src/state.rs`: reading and writing `edgeBuilds`.
- `crates/nodus-ui/src/settings/edge.rs` (the section), `settings/mod.rs`, `shell/title_bar.rs`.
- `packaging/macos/bundle.sh` and `.github/workflows/release.yml`: `NodusBuildCommit`.

- **EDGE-001** **Who sees it.** Settings › Updates shows an `Edge builds` section only when all three hold, and no one else ever sees it:
  - this copy is packaged (`NODUS_PACKAGED`) and on a Mac;
  - a project on one of its boards is a Nodus checkout: its folder has `packaging/macos/bundle.sh` and `crates/nodus/Cargo.toml`, and its origin is on GitHub;
  - the keychain has a `Developer ID Application` identity whose team is this copy's team (`security find-identity -v -p codesigning`, matching `(<TEAM>)`). Without that identity, a build couldn't keep macOS's permissions (REL-046).
- **EDGE-002** **Settings.** `edgeBuilds: { on, project? }` in `settings.json`, off by default. `project` is the checkout's project id, asked for only when there are several.
- **EDGE-003** **Releases while on.** While edge builds are on, the updater doesn't check GitHub for releases (UPD), because main is always ahead of the latest one. Turning it off brings the check back. A copy built from main at version X.Y.Z then takes the first release newer than X.Y.Z.
- **EDGE-004** **When it builds.**
  - It builds whenever `origin/<default>` of the project is ahead of this copy's commit (EDGE-007).
  - While on, Nodus fetches every 2 minutes. `nodus.edge().landed(project)` fetches at once, for anything that knows main just moved.
  - One build runs at a time. If main moves during a build, one more build follows it, for the newest commit.
- **EDGE-005** **Where.** A detached worktree of the project's repository at `<userData>/edge/checkout` (`git worktree add --detach`, then `git checkout --detach origin/<default>` for each build). It has its own `CARGO_TARGET_DIR`, `<userData>/edge/target`, kept warm between builds. Nodus's release profile has no LTO, so a build after a small change only rebuilds the crates that changed.
- **EDGE-006** **How.**
  - It runs `packaging/macos/bundle.sh arm64` (`x64` on an Intel Mac) with:
    - `NODUS_SIGN_IDENTITY` set to EDGE-001's identity;
    - `NODUS_BUILD_COMMIT` set to the commit;
    - `$CARGO_HOME/bin` (`~/.cargo/bin` without it) at the end of the PATH, since rustup puts `cargo` there and only the shell's startup files add it, which may not;
    - no `APPLE_*` variables, so there's no notarization.
  - It runs under `nice -n 10`, so the board stays smooth.
  - The output goes to `<userData>/edge/build.log`.
- **EDGE-007** **A copy knows its commit.** `bundle.sh` writes `NODUS_BUILD_COMMIT`, when given, into Info.plist as `NodusBuildCommit`, and `release.yml` passes `$GITHUB_SHA`. The app reads its own commit from its bundle. A copy without the key (1.0.61 and earlier) counts as the commit its tag `v<version>` points at.
- **EDGE-008** **Staging.** The built `dist/mac-<arch>/Nodus.app` is copied with `ditto` to `<userData>/updates/edge-<sha7>/Nodus.app`, since the swap moves it. It's then staged through the updater's `stage_local`, which runs `verify`'s checks:
  - `codesign --verify --deep --strict`;
  - the same bundle id;
  - the same team.

  The version check compares the bundle with itself, since there's no release to compare it to. The state becomes `UpdateState::Ready` with `edge: { commit, count, subjects }`, `count` being `git rev-list --count <this copy>..<built>`.
- **EDGE-009** **Restarting.**
  - The title bar's button reads `Restart · 3 changes` for an edge build, instead of `Restart to Update`.
  - Settings reads `Main at a1b2c3d is ready: 3 changes since this copy.`, with the changes' subjects (at most 10, then `and N more`).
  - The restart is the updater's own, the same swap as a release (UPD-061/062).
- **EDGE-010** **A failed build** keeps any build already staged. Settings reads `The build of a1b2c3d failed`, with the log's last 20 lines and `Build again`. The title bar shows nothing. The next move of main builds again.
- **EDGE-011** **The section** holds:
  - `Build main after each change` (the switch);
  - the project, when there are several;
  - the state line: `Up to date with main (a1b2c3d)`, `Building a1b2c3d… 2:31`, `Ready to restart` or EDGE-010's words;
  - `Build now`;
  - the edge folder's size, with `Remove build files` while it's off.
- **EDGE-012** **The version line** in Settings, on a copy built from main: `1.0.62 · edge a1b2c3d`.

## Not covered yet

- Edge builds on Windows.
- Branches other than the default.
