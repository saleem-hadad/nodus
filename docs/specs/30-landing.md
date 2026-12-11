# 30 · Landing on main

Not built yet. A rail can now **land** its tickets on main instead of ending each one with a pull request. When a ticket's session reports it done, Nodus brings the ticket's branch up to date with main, runs the rail's checks on that, and pushes it to main itself. One rail then does both building and shipping: a ticket is done once it's on main. Alongside it, **edge builds** let the person building Nodus try main a few minutes after a change lands, without waiting for a release.

Why: on Nodus's own board, every ticket went through a pull request that a second rail (Release) merged after about 25 minutes of CI, and every `update-branch` after a peer's merge started that wait again. Nobody reviewed those pull requests, and the second rail resolved conflicts in code it hadn't written. That's how one block got merged in twice and two identical count bumps broke main. Landing gives conflicts back to the session that wrote the code, tests each ticket on top of the one before it, and needs no pull request at all. Users stay protected by the release, which runs CI before it builds anything.

Decided with the user (2026-12-11):
- Reaching main: **land** (rebase, the rail's checks, push), done by Nodus as the last part of Checks, not by Claude.
- When CI on main goes red after a landing: **fix forward**. The ticket that landed goes back to its session, which lands a fix on top. Nothing is reverted.
- Releases: **daily on a schedule**, if anything landed (§ Using it on Nodus).
- Trying changes: **local edge builds**, which rebuild main on this Mac after each landing and offer a restart.
- Order: build landing first, then switch Nodus's board over.

**Words.** To **land** a ticket is to put its commits on the repository's default branch (called `main` here and shown by its real name in the app): rebase onto it, check, push. A **landing rail** is a rail set to land. An **edge build** is a copy of Nodus built on this Mac from main.

The spec has five parts, one build ticket each: **(A)** the core comes first. **(B)** Claude's words and tools, **(C)** CI on main and fixing forward, and **(D)** the board's UI each build on (A). **(E)** edge builds stands on its own and needs none of the others.

Sources, as planned (new files marked so):
- `crates/nodus-domain/src/rail.rs`: `BoardRail.lands` (`Lands`), `TicketResults.landed` (`Landed`), `CheckStep.kind` gains `rebase` and `land`, `CheckEnd` gains `conflict` and `couldntLand`, `BoardTicket.main_ci`; `DraftedRail.lands`.
- `crates/nodus-board/src/rails/`: `mod.rs` (`RailPatch.lands`, `change_rail`, `finish_on`), `checks.rs` (`CheckPlan::of` runs on a landing rail, `new_run` adds the rebase and land steps, `end_check_run` for `conflict` and `couldntLand`), `text.rs` (`first_prompt` and `FINISH_RULES` on a landing rail, the conflict, push and CI-on-main blocks), `order.rs` (`is_ready` waits for a need's pull requests to merge), `outputs.rs` (`ticket_done` keeps `landed`), `brain.rs`, `tools.rs`.
- `crates/nodus-core/src/rails/`: `checks.rs` (`run_checks` on a landing rail: rebase, commands, agent checks, push, all in the project's turn), `land.rs` (new: fetching, rebasing, pushing, closing pull requests), `main_ci.rs` (new, part C: following CI on main), `worktrees.rs` (`ticket_worktree` starts from main on a landing rail), `mod.rs` (`rails:change`).
- `crates/nodus-tools/src/schema.rs`: `create_rail`'s `lands`, the descriptions that say a ticket "opens a pull request".
- `crates/nodus-actions/src/`: `rail_draft.rs`, `checks_draft.rs`, `check_agent.rs`, `ticket_draft.rs` (their words about pull requests).
- `crates/nodus-ui/src/board/`: `rails.rs` (`Ends with` in the rail's menu), `rail_sentence.rs`, `cards/rail.rs` (steps, the commit chip, CI on main), `cards/ticket.rs` (state lines), `rail_lane.rs`.
- Part E: `crates/nodus-updater/src/updater.rs` (`stage_local`, `verify` for a local copy), `crates/nodus-core/src/edge.rs` (new: the edge builder), `crates/nodus-domain/src/update.rs` (`UpdateState::Ready` with `edge`), `crates/nodus-store` settings (`edgeBuilds`), `crates/nodus-ui/src/settings/mod.rs` and `shell/title_bar.rs`, `packaging/macos/bundle.sh` and `Info.plist` (`NodusBuildCommit`), `.github/workflows/release.yml` (sets it).
- `.github/workflows/ci.yml`: pushes to main stop cancelling each other (LAND-034).

## Part A · The core

### Data

- **LAND-001** `BoardRail` (RAIL-001) gains `lands`, written after `checks`. It's `"main"` when the rail lands its tickets, and left out when its tickets end with a pull request, as before. A copy of Nodus from before keeps the field it doesn't know (`extra`) and treats the rail as a pull-request rail.
- **LAND-002** `rails:change`'s patch takes `lands`: `"main"` or `null`. Turning landing on fails, leaving the rail as it was, when:
  - the rail has no command that runs here (CHECK-004: not `off`, not `ciOnly`): `A rail that lands on main needs checks first`;
  - its processor isn't `fresh` (RAIL-069): `Only a rail with a fresh session per ticket lands on main`;
  - it's on a server's board (CHECK-134): `Rails on a server don't land on main yet`.
  
  On a landing rail, a checks change that would leave no command that runs here also fails with `A rail that lands on main needs checks first`. ⌘Z's patch (RAIL-186) carries `lands` like any other field.
- **LAND-003** `TicketResults` (TICKET-001) gains `landed`: `Landed { commit, branch, commits, at }`. `commit` is the main commit the push left, `branch` is the default branch's name, `commits` are the ticket's commits that went on, oldest first (at most 50), and `at` is when (ms). It's kept wherever the ticket goes. A copy (RAIL-104) starts without it.
- **LAND-004** `CheckStep.kind` (CHECK-006) gains `rebase` (label `Up to date with main`) and `land` (label `Land on main`). `CheckEnd` gains:
  - `conflict`: the ticket's commits conflict with main. It goes back to its session without spending a try (LAND-012).
  - `couldntLand`: git refused the push for a reason that isn't main moving. The ticket needs the user (LAND-014).
  
  A copy of Nodus from before reads an unknown kind or end as SHAPE-030's lenient records do.

### A ticket on a landing rail

- **LAND-010** **Where it starts.** A ticket's worktree on a landing rail starts from `origin/<default>` after a fetch. RAIL-072's stacking doesn't apply, because a need on a landing rail is done only once it's on main. A ticket that comes in with a worktree of its own (moved from another rail, RAIL-103) keeps it, and landing rebases it.
- **LAND-011** **Waiting for needs from elsewhere.** A ticket on a landing rail whose need is done on a pull-request rail, but whose pull requests aren't all merged, isn't ready (`order.rs` `is_ready`). Its state line reads `Waiting for #212 to merge`. Merged is what the drawer already knows (`drawer.rs` `refresh_prs`), or a `gh pr view` at most every 2 minutes.
- **LAND-012** **What its session is told.** On a landing rail, RAIL-061's worktree sentence becomes:
  
  > You're in a worktree of your own, on the branch {branch}, which starts from origin/{default}. Work only on this ticket. When it's done, commit your work on this branch, with the ticket's number at the end of each commit's subject, like `Show the rail's pace (T-41)`. Don't push and don't open a pull request: once you call finish_ticket, Nodus runs the rail's checks and lands your commits on {default} itself.
  
  `FINISH_RULES` leaves out the pull request's URL on a landing rail, and CHECK-032's checks section doesn't mention CI on a pull request.
- **LAND-013** **The landing run.** When its session reports it done, a ticket on a landing rail becomes `checking` (CHECK-005). LAND-002 makes sure there's always a command to run. Its run is, in order:
  1. **Up to date with main** (`rebase`):
     - `git fetch origin <default>`.
     - The worktree must have no changes to tracked files (`git status --porcelain --untracked-files=no`). If it has some, the step fails as a failed try, with `Uncommitted changes in: <files>. Commit them or undo them.` Untracked files are ignored, since they're never pushed.
     - Then `git rebase origin/<default>`.
     - With no commits ahead of `origin/<default>` after the rebase, the rest is skipped and the ticket is done with `Nothing to land`, as CHECK-017's "no commits on this rail" is.
     - A conflict: `git rebase --abort`, and the run ends `conflict` (LAND-012's retry), with the conflicting files in the step's `tail`.
  2. **The Before line and the commands** (CHECK-010…), on the rebased commit.
  3. **The agent checks** (part C of spec 28), on the rebased commit. On a landing rail they read the diff `origin/<default>..HEAD` and the ticket's report instead of a pull request.
  4. **Land on main** (`land`):
     - `git fetch origin <default>`.
     - If main moved since step 1, rebase again. If that brought in commits, steps 2 and 3 run again on the new commit.
     - Then `git push origin HEAD:refs/heads/<default>`, never forced.
     - A push refused as not a fast-forward goes back to the fetch.
     - After three rounds without a push, the run ends `couldntLand` with `Main kept moving`.
  
  The whole run holds the project's checks turn (spec 28's per-project mutex, `Checks.turns`), so two tickets of one project never land at the same time, and each is checked on top of the one before. The rails step lock (`Rails.step`) is never held while git or a command runs. A ticket waiting for the turn reads `Waiting to land · after T-42`. CI on a pull request (part B of spec 28) never runs on a landing rail. There, `ci` means CI on main after landing (part C).
- **LAND-014** **How the run ends.**
  - `passed`: the push went through. The ticket is done (`finish_on`, `ticket_done`) with `results.landed`, and the rail's arrows act as before.
  - `failed`: a command or an agent check failed, or there were uncommitted changes. It's a failed try, as in CHECK-020.
  - `conflict`: back to its session, with no try spent. The retry reads:
    
    > Main moved since you started, and your commits conflict with it in: {files}. Run git rebase origin/{default}, resolve each conflict keeping both what main changed and what this ticket does, run the checks, and call finish_ticket again.
    
    The third conflict on one ticket makes it need the user instead: `Kept conflicting with main`.
  - `couldntLand`: the ticket needs the user, with git's last lines. For example, branch protection that only takes pull requests: `Couldn't push to main: <git's words>`. The rail's footer suggests `End with a pull request instead`.
  - `couldntRun` (a command that isn't there): as in CHECK-021.
- **LAND-015** **Pull requests left open.** A ticket that still has open pull requests from its branch (it came from a pull-request rail, say) gets them closed once it lands, through `gh pr close <n> --comment "Landed on main as <sha7> by Nodus (T-41)."`. Then its remote branch is deleted, unless an open pull request is based on it. Neither failing changes the ticket: a line goes in the app log (PLAT-142).
- **LAND-016** **Afterwards.** The ticket's local branch has nothing that isn't on main, so RAIL-075/076 retire it with its worktree as before. A landing rail never pushes a ticket's branch, so there's nothing on the remote to clean up.

## Part B · Claude's words and tools

- **LAND-020** `create_rail` (TOOL, CHECK-031) takes `lands`: `"main"`, described as "land each ticket on the default branch after the rail's checks, instead of opening a pull request; needs command checks". `list_rails` shows each rail's `lands`.
- **LAND-021** Every description and prompt that says a ticket "opens a pull request" says it "opens a pull request, or lands on main when its rail does": `create_rail`, `create_ticket`, `list_rails`, `add_tickets`, `mark_ticket_done`, `split_ticket` and `finish_ticket` in `nodus-tools` `schema.rs`. `finish_ticket`'s `pull_requests` says "none on a rail that lands on main". The same change goes in the brain's words (`brain.rs`), the views' brains and skill (`nodus-views` `brains.rs`, `guide-2.txt`, `head.md`, `tickets.html`), and the drafts (`rail_draft.rs`, `ticket_draft.rs`).
- **LAND-022** What the brain hears (RAIL-110): `T-41 landed on main as a1b2c3d`, `T-41 conflicts with main, back to its session`, `T-41 couldn't land: <reason>`, and part C's `CI on main failed after T-41`.
- **LAND-023** Claude's checks drafts (`checks_draft.rs`) on a landing rail: CI means CI on main after landing. Each draft keeps at least one command that runs here, since LAND-002 needs one. An agent check's run (`check_agent.rs`) on a landing rail reads the diff and the report (LAND-013 step 3).
- **LAND-024** A rail's draft (RAIL-151, `rail_draft.rs`) never sets `lands` by itself. Only the user or a session's explicit `create_rail` does.

## Part C · CI on main, and fixing forward

- **LAND-030** A landing rail with `ci: true` follows CI on main after each landing. The ticket is already done when it lands, and its arrows have acted. `BoardTicket.mainCi` holds `{ state, commit, run?, jobs, since }`, with CHECK-006's `CiWait` states and `CiJob`s, and is shown on its card (LAND-052).
- **LAND-031** **Which run counts.** The workflow runs on the default branch whose head is the landed commit, or a later commit on main, since a later push's run covers the earlier commits. They're polled every 30 s through `gh`, the way `ci.rs` asks, for at most 60 minutes after the push. A run that's cancelled because a later push superseded it hands over to the next one. Runs are matched by `headSha` across the branch's runs, not with a `head_sha` filter, which can miss runs during GitHub outages.
- **LAND-032** **Flakes.** A failed job is rerun once, under CHECK-045's rules. A "not acquired by Runner" cancellation is rerun and doesn't count as that one rerun.
- **LAND-033** **Red after a rerun means fixing forward.**
  - The ticket whose landed commit is the failing run's head goes back to `working` on its rail, ahead of the rail's other ready tickets. It takes a place by pace.
  - Its session gets a retry if it's still on the board, or else a fresh session, in a worktree from `origin/<default>`.
  - The retry reads:
    
    > CI on main failed after this ticket landed as {sha7}: {each failed job, with its log's last lines}. Landed since main was last green: {tickets}. Fix it forward: commit a fix starting from origin/{default} and call finish_ticket. Nodus lands it as before.
  - It counts as a try (RAIL-080). When the run's head isn't a ticket's commit (it was pushed from somewhere else), nothing goes back. The rail's footer reads `CI on main is failing` with the run's link, and the brain hears it.
- **LAND-034** **Nodus's own CI.** `ci.yml`'s concurrency cancels in-progress runs on every push, so with tickets landing every few minutes, CI on main would never finish. It changes to cancel only pull request runs: `cancel-in-progress: ${{ github.event_name == 'pull_request' }}`.

## Part D · The board

- **LAND-050** **The rail's menu** (`rails.rs` `rail_menu`) gains `Ends with ›` with `A pull request` and `Landing on main` (the default branch's real name), the current one ticked.
  - `Landing on main` is greyed, with the detail `Needs checks first`, while the rail has no command that runs here. `Add checks` sits above it.
  - On a `session` or `none` rail, or on a server's board, it's greyed with LAND-002's words.
  - A change is one ⌘Z step (RAIL-186).
- **LAND-051** **The rail's sentence** (RAIL-160, `rail_sentence.rs`) gains the ending part: `…and opens a pull request` or `…and lands it on main`. Its menu is LAND-050's two items. `rail_lane.rs`'s "ends in a pull request" follows the rail's setting.
- **LAND-052** **Ticket cards** (`cards/rail.rs`, `cards/ticket.rs`):
  - The checking steps show `Up to date with main` first and `Land on main` last, with their states.
  - The state lines are `Waiting to land · after T-42`, `Landing…`, `Conflicts with main · back to its session` and `Couldn't land`.
  - A landed ticket shows its commit as a chip (`a1b2c3d`, monospace) where the pull request's chip goes. It opens `https://github.com/<owner>/<repo>/commit/<sha>`.
  - CI on main shows beside it as a small mark with `CI on main` and its state: running, passed, or failed with the run's link.
  - A ticket that's fixing forward reads `CI on main failed · fixing`.
- **LAND-053** **The rail's footer** (RAIL-024): `Landing T-41…` while a push is under way, and part C's `CI on main is failing`.

## Part E · Edge builds

For the person building Nodus: try main within minutes of a landing.

- **EDGE-001** **Who sees it.** Settings › Updates shows an `Edge builds` section only when all three hold, and no one else ever sees it:
  - this copy is packaged (`NODUS_PACKAGED`) and on a Mac;
  - a project on one of its boards is a Nodus checkout: its folder has `packaging/macos/bundle.sh` and `crates/nodus/Cargo.toml`, and its origin is on GitHub;
  - the keychain has a `Developer ID Application` identity whose team is this copy's team (`security find-identity -v -p codesigning`, matching `(<TEAM>)`). Without that identity, a build couldn't keep macOS's permissions (REL-046).
- **EDGE-002** **Settings.** `edgeBuilds: { on, project? }` in `settings.json`, off by default. `project` is the checkout's project id, asked for only when there are several.
- **EDGE-003** **Releases while on.** While edge builds are on, the updater doesn't check GitHub for releases (UPD), because main is always ahead of the latest one. Turning it off brings the check back. A copy built from main at version X.Y.Z then takes the first release newer than X.Y.Z.
- **EDGE-004** **When it builds.**
  - It builds whenever `origin/<default>` of the project is ahead of this copy's commit (EDGE-007).
  - While on, Nodus fetches every 2 minutes, and right after a ticket of that project lands (LAND-014).
  - One build runs at a time. If main moves during a build, one more build follows it, for the newest commit.
- **EDGE-005** **Where.** A detached worktree of the project's repository at `<userData>/edge/checkout` (`git worktree add --detach`, then `git checkout --detach origin/<default>` for each build). It has its own `CARGO_TARGET_DIR`, `<userData>/edge/target`, kept warm between builds. Nodus's release profile has no LTO, so a build after a small change only rebuilds the crates that changed.
- **EDGE-006** **How.**
  - It runs `packaging/macos/bundle.sh arm64` (`x64` on an Intel Mac) with:
    - `NODUS_SIGN_IDENTITY` set to EDGE-001's identity;
    - `NODUS_BUILD_COMMIT` set to the commit;
    - no `APPLE_*` variables, so there's no notarization.
  - It runs under `nice -n 10`, so the board stays smooth.
  - The output goes to `<userData>/edge/build.log`.
- **EDGE-007** **A copy knows its commit.** `bundle.sh` writes `NODUS_BUILD_COMMIT`, when given, into Info.plist as `NodusBuildCommit`, and `release.yml` passes `$GITHUB_SHA`. The app reads its own commit from its bundle. A copy without the key (1.0.60 and earlier) counts as the commit its tag `v<version>` points at.
- **EDGE-008** **Staging.** The built `dist/mac-<arch>/Nodus.app` is copied with `ditto` to `<userData>/updates/edge-<sha7>/Nodus.app`, since the swap moves it. It's then staged through the updater's new `stage_local`, which runs `verify`'s checks:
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
- **EDGE-012** **The version line** in Settings, on a copy built from main: `1.0.60 · edge a1b2c3d`.

## Using it on Nodus

Not app behavior: how Nodus's own board switches over once parts A–D ship and this Mac runs that release.

1. **Let Release empty itself.** Whatever it holds when the switch comes (today: #212–#215, `Release v1.0.61`, TestFlight build 4) merges and ships the old way. New work stops going there.
2. **Building becomes the one rail.** No new rail, so the tickets waiting on Building stay where they are:
   - Add checks: CI's three (`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`). Windows clippy through the stand-in `llvm-rc` catches Windows-only imports here, before the push.
   - Turn CI on (CI on main).
   - Set `Ends with › Landing on main`.
   - Delete its arrow to Release. Fixer's and Router's arrows already lead to Building.
3. **Archive the Release rail.** Its brain's 2-hour idle release goes with it.
4. **Turn on edge builds** in Settings › Updates.
5. **Add the daily release**, a scheduled action (spec 20) on the Nodus project, every day at 09:00:
   
   > Cut today's Nodus release if anything shipped since the last one. In a worktree off origin/main: list the commits since the latest v* tag that aren't "Version x.y.z". If there are none, say so and stop. If main's latest CI run is failing, stop and say which run. Otherwise bump the patch version in [workspace.package] of Cargo.toml, run cargo update -w --offline, commit "Version X.Y.Z" and push it to main (if main moved, rebase and push again). Run gh workflow run release.yml --ref main -f version=X.Y.Z -f publish=true and block on it in the foreground, rerunning "not acquired by Runner" jobs and the NSIS 618 download flake once. Then put a ## Highlights section above the generated notes, written for users from the commits' subjects.
   
   What's new slides still come from feature work: a feature's chain of tickets ends with its slide ticket, as it does today, so a daily release only ships slides that have already landed.
6. **GitHub.** Branch protection on main asks for a pull request with no approvals, but `enforce_admins` is off, so the account Nodus pushes with gets past it. Leave it, or allow pushes outright.

## Not covered yet

- Rails on a server's board: checks don't run there yet (CHECK-134).
- A `session` rail (one session for every ticket) landing.
- Agent checks that judge pictures: on a landing rail they see the diff and the report, not a pull request's pictures.
- Landing on a branch other than the default.
- Edge builds on Windows.
- Testing several tickets together before any lands (a merge queue's batches). The turn lands one at a time, each checked on top of the last.
