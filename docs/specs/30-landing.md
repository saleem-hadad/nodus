# 30 · Landing on main

Parts A (T-239), B (T-240), C (T-241), D (T-242) and E (T-244) are built. A rail can now **land** its tickets on main instead of ending each one with a pull request. When a ticket's session reports it done, Nodus brings the ticket's branch up to date with main, runs the rail's checks on that, and pushes it to main itself. One rail then does both building and shipping: a ticket is done once it's on main. Alongside it, **edge builds** let the person building Nodus try main a few minutes after a change lands, without waiting for a release.

Why: on Nodus's own board, every ticket went through a pull request that a second rail (Release) merged after about 25 minutes of CI, and every `update-branch` after a peer's merge started that wait again. Nobody reviewed those pull requests, and the second rail resolved conflicts in code it hadn't written. That's how one block got merged in twice and two identical count bumps broke main. Landing gives conflicts back to the session that wrote the code, tests each ticket on top of the one before it, and needs no pull request at all. Users stay protected by the release, which runs CI before it builds anything.

Decided with the user (2026-12-11):
- Reaching main: **land** (rebase, the rail's checks, push), done by Nodus as the last part of Checks, not by Claude.
- When CI on main goes red after a landing: **fix forward**. The ticket that landed goes back to its session, which lands a fix on top. Nothing is reverted.
- Releases: **daily on a schedule**, if anything landed (§ Using it on Nodus).
- Trying changes: **local edge builds**, which rebuild main on this Mac after each landing and offer a restart.
- Order: build landing first, then switch Nodus's board over.

**Words.** To **land** a ticket is to put its commits on the repository's default branch (called `main` here and shown by its real name in the app): rebase onto it, check, push. A **landing rail** is a rail set to land. An **edge build** is a copy of Nodus built on this Mac from main.

The spec has five parts, one build ticket each: **(A)** the core comes first. **(B)** Claude's words and tools, **(C)** CI on main and fixing forward, and **(D)** the board's UI each build on (A). **(E)** edge builds stands on its own and needs none of the others.

Sources (new files marked so; parts A, B, C and D as built in T-239, T-240, T-241 and T-242, the rest as planned):
- `crates/nodus-domain/src/rail.rs`: `BoardRail.lands` (`Lands`, read leniently, and `lands_on_main`), `TicketResults.landed` (`Landed`), `BoardTicket.conflicts`, `CheckStep.kind` gains `rebase` and `land` (`CheckRun::lands`), `CheckEnd` gains `conflict` and `couldntLand`; part C's `BoardTicket.main_ci` (`MainCi`, read leniently, and `fixing_forward`) and `BoardRail.main_ci_failing` (`MainCiFailing`). A rail's draft has no `lands` (LAND-024).
- `crates/nodus-board/src/rails/`: `landing.rs` (new: LAND-002's `refusal`, the steps' and the user's words, `merged_prs`, `check_anew` when main moved, and `end_landing` with `Landing`: landed, nothing to land, a conflict's retry, couldn't land), `mod.rs` (`RailPatch.lands`, `change_rail` checks the rail as the whole patch leaves it), `setup.rs` (`rail_patch`, `settle_step`), `checks.rs` (`CheckPlan.lands`, `new_run` adds the rebase and land steps, `mark_commit` skips nothing for want of commits on a landing run, `RunEnded::Conflict`, `set_rail_checks` refuses as LAND-002 says), `text.rs` (`first_prompt` and `FINISH_RULES_LANDING` on a landing rail, `conflict_prompt`, a failed landing step's block; part C's CI-on-main blocks), `order.rs` (`Tickets::knowing_merged`, `unmerged`, `is_ready`), `outputs.rs` (a copy starts without `landed`, moving on forgets `conflicts`); part B's `brain.rs` (the playbook, `landed_text`, `conflict_text`, `couldnt_land_text`, `heard_as`), `mod.rs` (`finish_heard`), `turns.rs` (`ticket_couldnt_land`), `checks.rs` (`RunEnded::CouldntLand`), `landing.rs` (`end_landing` tells the brain), `tools.rs` (`list_rails`'s `lands`), `create_rail.rs` (`lands`) and `setup.rs` (a draft keeps a landing rail's processor); part C's `landing.rs` (`end_landing` starts `mainCi`, `main_ci_of`, `main_ci`, `main_ci_failed` with `FixForward`, `since_green`, `fixing`), `text.rs` (`fix_forward`, `fix_forward_prompt`, `fixing_prompt`), `brain.rs` (`main_ci_failed_after`, `main_ci_failed_while`, `main_ci_failed_on`), `order.rs` (`to_start` puts a ticket fixing forward first) and `turns.rs` (`ticket_start` tells a fresh session what failed).
- `crates/nodus-core/src/rails/`: `checks.rs` (`run_checks` hands a landing run to `land.rs`; `run_commands` in a turn the run holds; `check_run_ended`, and part B's `CouldntLand`), `land.rs` (new: fetching, rebasing, pushing, the landing run in the project's turn, closing pull requests, and LAND-011's `gh pr view`s, `Merges`), `agents.rs` (`run_agents` on a landing run), `engine.rs` (`start_ready` knows merged pull requests; `work_fresh` tells a moved-in worktree where it lands), `main_ci.rs` (new, part C: `MainCiWatch` and `follow_main_ci`, at each step), `ci.rs` (part C shares its `gh` words and times), `../drawer.rs` (part C shares `Repo::from_remote`), `worktrees.rs` (`ticket_worktree` starts from main on a landing rail), `mod.rs` (`rails:change`; part B: `rails:draft-checks` and `rails:change-checks` say whether the rail lands).
- `crates/nodus-tools/src/`: `schema.rs` (`create_rail`'s `lands`, the descriptions that said a ticket "opens a pull request"), `handlers.rs` (`create_rail` with `lands` on a server); `tests/fixtures/tools.json`.
- `crates/nodus-views/src/`: `brains.rs` (`TICKETS_NOTE`), `page/guide-2.txt`, `skill/head.md`, `skill/tickets.html` (part B).
- `crates/nodus-actions/src/`: `check_agent.rs` (part A: `AgentAsk.report` and `AGENT_LANDING_SYSTEM_PROMPT`); `rail_draft.rs`, `checks_draft.rs` (`ChecksAsk.lands`, `lands` for `add_check` and `change_checks`, `ABOUT_LANDING_CHECKS`), `ticket_draft.rs` (part B: their words about pull requests).
- `crates/nodus-ui/src/board/`: `rail_landing.rs` (new: `Ends with` and its two endings, `rails:origin`'s answer, the footer's words, the driver's report), `rails.rs` (`Ends with` in the rail's menu, `lands` in `change_rail`), `menus.rs`, `canvas.rs`, `rail_sentence.rs` (`Part::Ends`), `rail_checks.rs` (`ci_row`), `cards/rail.rs` (the steps' words, the commit chip, CI on main, the footer), `cards/ticket.rs` (state lines), `rail_lane.rs` (`explanation`), `components/icon.rs` (`GitMerge`), `automation.rs`; in `nodus-board`, `rails/landing.rs` (`cant_land`, `state_line`, `landing_now`, `couldnt_land_on`, `board_branch`, `commit_url`) and `rails/text.rs` (`Part::Ends`, `ending`, the sentence's `branch`); in `nodus-core`, `rails/land.rs` (`RepoOrigin`, `repo_origin`) and `rails/mod.rs` (`rails:origin`).
- Part E: `crates/nodus-updater/src/updater.rs` (`stage_local`, `verify` for a local copy), `crates/nodus-core/src/edge.rs` (new: the edge builder), `crates/nodus-domain/src/update.rs` (`UpdateState::Ready` with `edge`), `crates/nodus-store` settings (`edgeBuilds`), `crates/nodus-ui/src/settings/mod.rs` and `shell/title_bar.rs`, `packaging/macos/bundle.sh` and `Info.plist` (`NodusBuildCommit`), `.github/workflows/release.yml` (sets it).
- `.github/workflows/ci.yml`: pushes to main stop cancelling each other (LAND-034).

## Part A · The core

### Data

- **LAND-001** `BoardRail` (RAIL-001) gains `lands`, written after `checks`. It's `"main"` when the rail lands its tickets, and left out when its tickets end with a pull request, as before. A copy of Nodus from before keeps the field it doesn't know (`extra`) and treats the rail as a pull-request rail. A value this version can't read is taken as none, as SHAPE-022's style keys are, so the rail stays readable. Only a `fresh` rail lands (`lands_on_main`): a `session` or `none` rail that a copy from before left with `lands` ends with pull requests.
- **LAND-002** `rails:change`'s patch takes `lands`: `"main"` or `null`. Turning landing on fails, leaving the rail as it was, when:
  - the rail has no command that runs here (CHECK-004: not `off`, not `ciOnly`): `A rail that lands on main needs checks first`;
  - its processor isn't `fresh` (RAIL-069): `Only a rail with a fresh session per ticket lands on main`;
  - it's on a server's board (CHECK-134): `Rails on a server don't land on main yet`.
  
  On a landing rail, a checks change that would leave no command that runs here also fails with `A rail that lands on main needs checks first`, and so does Claude's checks (CHECK-087); a processor change away from `fresh` fails with `Only a rail with a fresh session per ticket lands on main`. The refusals are checked on the rail as the whole patch leaves it, so ⌘Z's patch (RAIL-186), which carries `lands` like any other field (`rail_patch`, `settle_step`), can put checks and landing back together. A patch that fails changes nothing, the other fields it had included (changed in T-239: before, a checks change past 20 lines kept the fields applied ahead of it). The app refuses a server's board without asking the server, and a server refuses it too.
- **LAND-003** `TicketResults` (TICKET-001) gains `landed`: `Landed { commit, branch, commits, at }`. `commit` is the main commit the push left, `branch` is the default branch's name, `commits` are the ticket's commits that went on, oldest first (the first 50), and `at` is when (ms). It's kept wherever the ticket goes. A copy (RAIL-104) starts without it. One this version can't read is taken as none. `BoardTicket` gains `conflicts` (left out at 0): how often its commits conflicted with main on this rail (LAND-014). It goes back to 0 as the ticket lands, moves on (RAIL-103) or is retried by the user (RAIL-084), and a copy starts at 0.
- **LAND-004** `CheckStep.kind` (CHECK-006) gains `rebase` (id `rebase`, label `Up to date with main`, text `git rebase origin/main`) and `land` (id `land`, label `Land on main`, text `git push origin HEAD:refs/heads/main`), first and last among a run's `steps`. A run is begun with `main` in them, and the core names the default branch by its real name as it learns it. A failed `rebase` keeps its words in `reason` (uncommitted changes) or the conflicting files in `tail`; a failed `land` keeps its words in `reason` and git's last lines in `tail`. `CheckEnd` gains:
  - `conflict`: the ticket's commits conflict with main. It goes back to its session without spending a try (LAND-014).
  - `couldntLand`: git refused the push for a reason that isn't main moving. The ticket needs the user (LAND-014).
  
  A copy of Nodus from before reads an unknown kind or end as SHAPE-030's lenient records do.

### A ticket on a landing rail

- **LAND-010** **Where it starts.** A ticket's worktree on a landing rail starts from `origin/<default>` after a fetch (`git fetch origin <default>`, each time, not RAIL-073's once a minute). RAIL-072's stacking doesn't apply, because a need on a landing rail is done only once it's on main. A ticket that comes in with a worktree of its own (moved from another rail, RAIL-103) keeps it, and landing rebases it.
- **LAND-011** **Waiting for needs from elsewhere.** A ticket on a landing rail whose need is done on a pull-request rail, but whose pull requests aren't all merged, isn't ready (`order.rs` `is_ready`). What it waits for (`unmerged`) is its needs' `results.prs`, a need's copies' among them, unless the need or a copy of it landed; a need with none holds nothing up. Its state line reads `Waiting for #212 to merge` (part D). Merged is what the board's cards already know (`drawer.rs` `refresh_prs`, DRAWER-012), or a `gh pr view <url> --json state` in the project's folder at most every 2 minutes for each, asked at a step of the rails but apart from it, the rails stepped again when one was merged.
- **LAND-012** **What its session is told.** On a landing rail, RAIL-061's worktree sentence becomes:
  
  > You're in a worktree of your own, on the branch {branch}, which starts from origin/{default}. Work only on this ticket. When it's done, commit your work on this branch, with the ticket's number at the end of each commit's subject, like `Show the rail's pace (T-41)`. Don't push and don't open a pull request: once you call finish_ticket, Nodus runs the rail's checks and lands your commits on {default} itself.
  
  `{default}` is the start's name without `origin/`. A ticket that came with a worktree of its own is told it starts from `origin/<default>` too, since landing rebases it there, and RAIL-061's `This ticket already has …: push to that branch` is left out. `FINISH_RULES` leaves out the pull request's URL on a landing rail (`FINISH_RULES_LANDING`), and CHECK-032's checks section doesn't mention CI on a pull request, nor `ciOnly` commands, which count for CI only.
- **LAND-013** **The landing run.** When its session reports it done, a ticket on a landing rail becomes `checking` (CHECK-005). LAND-002 makes sure there's always a command to run. Its run is, in order:
  1. **Up to date with main** (`rebase`):
     - A rebase a run left mid-way (the app quit) is aborted first.
     - `git fetch origin <default>`. Without an `origin` to land on (`origin/HEAD`, or the worktree's base on `origin`), or when the fetch fails, the step couldn't run: the ticket needs the user with `Checks couldn't run: Up to date with main` (CHECK-021, no try spent; `Check again` runs it anew).
     - The worktree must have no changes to tracked files (`git status --porcelain --untracked-files=no`). If it has some, the step fails as a failed try, with `Uncommitted changes in: <files>. Commit them or undo them.` Untracked files are ignored, since they're never pushed.
     - Then `git rebase origin/<default>`.
     - With no commits ahead of `origin/<default>` after the rebase, the rest is skipped, with `nothing to land` as each step's `reason`, and the ticket is done, as CHECK-016's "no commits on this rail" is. That CHECK-016 skip doesn't apply on a landing run: what goes on main is checked, even when it was all committed on an earlier rail.
     - A conflict: `git rebase --abort`, and the run ends `conflict` (LAND-014's retry), with the conflicting files in the step's `tail`. A rebase that fails otherwise is aborted too, and the step couldn't run.
  2. **The Before line and the commands** (CHECK-010…), on the rebased commit.
  3. **The agent checks** (part C of spec 28), on the rebased commit. On a landing rail they read the diff `origin/<default>..HEAD` and the ticket's report instead of a pull request: CHECK-063's system prompt says `A Claude Code session did a ticket in this worktree, and Nodus lands its commits on the default branch once its checks pass.` and judges from `the changes against the default branch (git diff), the files, and the session's report`; CHECK-064's base is `origin/<default>`, and its last section is `It lands on the default branch without a pull request. Its session reported:` and the report's summary (cut to 8000 units), or that first sentence alone with no summary.
  4. **Land on main** (`land`):
     - `git fetch origin <default>`. A fetch that fails here makes `Land on main` couldn't run.
     - If main moved since step 1, rebase again. If that brought in commits, steps 2 and 3 run again on the new commit (`check_anew`: the Before line, commands and agent checks pending again). A conflict now ends the run `conflict`, with the files in this step's `tail`.
     - Then `git push origin HEAD:refs/heads/<default>`, never forced.
     - A push refused as not a fast-forward goes back to the fetch.
     - After three rounds without a push, the run ends `couldntLand` with `Main kept moving` (the default branch's name, capitalized).
  
  The whole run holds the project's checks turn (spec 28's per-project mutex, `Checks.turns`), so two tickets of one project never land at the same time, and each is checked on top of the one before. The rails step lock (`Rails.step`) is never held while git or a command runs. A ticket waiting for the turn reads `Waiting to land · after T-42`. CI on a pull request (part B of spec 28) never runs on a landing rail. There, `ci` means CI on main after landing (part C).
- **LAND-014** **How the run ends.**
  - `passed`: the push went through. The ticket is done (`finish_on`, `ticket_done`) with `results.landed`, and the rail's arrows act as before.
  - `failed`: a command or an agent check failed, or there were uncommitted changes. It's a failed try, as in CHECK-020.
  - `conflict`: back to its session, with no try spent. The retry reads:
    
    > [Nodus] T-41 isn't finished: main moved since you started, and your commits conflict with it in: {files}. Run git rebase origin/{default}, resolve each conflict keeping both what main changed and what this ticket does, run the checks, and call finish_ticket again.
    
    It opens as RAIL-081's retry does, so RAIL-068 knows the turn is the ticket's; `main` is the default branch's name throughout. It's delivered into its latest session, resumed when it isn't running, and the ticket is `working` again with its `tries` as they were. The third conflict on one ticket (`conflicts`) makes it need the user instead: `Kept conflicting with main`. With its session gone from the board, it needs the user with `Conflicts with main in: {files}`. Its rail's brain hears of a conflict only with part B (LAND-022).
  - `couldntLand`: the ticket needs the user, with git's last lines on its `land` step. For example, branch protection that only takes pull requests: `Couldn't push to main: <git's words>`, git's words being what the remote said (its `remote:` lines) and the reason it gave the ref (`pre-receive hook declined`), up to 300 units. The rail's footer suggests `End with a pull request instead` (part D).
  - `couldntRun` (a command that isn't there): as in CHECK-021.
- **LAND-015** **Pull requests left open.** A ticket that still has open pull requests from its branch (it came from a pull-request rail, say) gets them closed once it lands, through `gh pr close <url> --comment "Landed on main as <sha7> by Nodus (T-41)."`. Its pull requests are those CHECK-040 gathers (its report's, its results', its sessions' cards'), each read with `gh pr view <url> --json state,headRefName`; those whose head is its branch are its branch's. When one was, its remote branch is deleted (`git push origin --delete <branch>`), unless an open pull request is based on it (`gh pr list --base <branch> --state open`). All of it happens after the run's end, outside the rails' step. Neither failing changes the ticket: a line goes in the app log (PLAT-142).
- **LAND-016** **Afterwards.** The ticket's local branch has nothing that isn't on main, so RAIL-075/076 retire it with its worktree as before. A landing rail never pushes a ticket's branch, so there's nothing on the remote to clean up.

## Part B · Claude's words and tools

- **LAND-020** `create_rail` (TOOL, CHECK-031) takes `lands`: `"main"`, described as "land each ticket on the default branch after the rail's checks, instead of opening a pull request; needs command checks". `list_rails` shows each rail's `lands`.
  - As built: `lands` comes after `checks` in the schema, described as `main to land each ticket on the default branch after the rail’s checks, instead of opening a pull request; needs command checks. Only when the user asks for it. Leave it out and each ticket opens a pull request.`
  - It's checked with the rest before anything changes. Anything but `"main"` (or null) fails with `lands must be main, to land each ticket on the default branch; leave it out for pull requests`. LAND-002's refusals say what to change: `A rail that lands on main needs checks first: give it checks.commands, or leave lands out` and `Only a rail with a fresh session per ticket lands on main: leave processor out, or leave lands out`. On a server, a call with `lands` fails with `Rails on a server don’t land on main yet` (`StoreHandlers.on_server`).
  - `list_rails` (and `create_rail`'s answer) gives `lands: "main"` after `checks` for a rail that lands (`lands_on_main`), and leaves it out otherwise.
- **LAND-021** Every description and prompt that says a ticket "opens a pull request" says it "opens a pull request, or lands on main when its rail does": `create_rail`, `create_ticket`, `list_rails`, `add_tickets`, `mark_ticket_done`, `split_ticket` and `finish_ticket` in `nodus-tools` `schema.rs`. `finish_ticket`'s `pull_requests` says "none on a rail that lands on main". The same change goes in the brain's words (`brain.rs`), the views' brains and skill (`nodus-views` `brains.rs`, `guide-2.txt`, `head.md`, `tickets.html`), and the drafts (`rail_draft.rs`, `ticket_draft.rs`).
  - As built: `mark_ticket_done` says `and the pull requests’ URLs, none on a rail that lands on main`, and its `pull_requests` and `finish_ticket`'s say `The pull requests’ URLs; none on a rail that lands on main.`; `finish_ticket` says `the pull request's URL (none on a rail that lands on main)`. `add_tickets` keeps `so each should be one pull request’s worth`, a size. `split_ticket`'s parts `each make one pull request, or land on main when your rail does`.
  - The brain's playbook (RAIL-122) also says its reports have tickets that `landed on main` or `conflicts with main`, splits into parts that `each make one pull request (or land on main once)`, and that `A ticket that conflicts with main goes back to its session by itself, with no try spent: leave it, and make waiting tickets that change the same code wait for it.`
  - `tickets.html`'s example `doneWhen` is `Its tests pass`, not `The pull request is open, with its tests passing`.
  - The prompts that are a pull-request rail's own keep their words: RAIL-061's worktree sentence, CHECK-063's, and the checks drafts' on a rail that doesn't land (LAND-023).
- **LAND-022** What the brain hears (RAIL-110): `T-41 landed on main as a1b2c3d`, `T-41 conflicts with main, back to its session`, `T-41 couldn't land: <reason>`, and part C's `CI on main failed after T-41`.
  - As built, these are RAIL-124's event texts, with the default branch's real name: `landed on main as a1b2c3d` in place of `is done: <summary>` (the event's kind `done`, through `finish_heard`), `conflicts with main, back to its session` (kind `failed`), and `couldn’t land: <reason>` in place of `needs the user: <reason>` (kind `needsYou`). No new kind is written, so a copy of Nodus from before still reads a rail's `pending`.
  - `end_landing` ends a run git refused with `RunEnded::CouldntLand`, and the core then calls `ticket_couldnt_land`, which is `ticket_needs_you` with that text. A third conflict, or one whose session is gone, is heard as `needs the user: …` as before.
  - Part C's lines, as built: `CI on main failed after it landed as a1b2c3d, back to fix it forward`, `…, while T-40 fixes it forward`, and `CI on main failed on d4e5f6a, pushed from elsewhere`, each of kind `failed`; `needs the user: CI on main kept failing after it landed` the third time (LAND-033).
- **LAND-023** Claude's checks drafts (`checks_draft.rs`) on a landing rail: CI means CI on main after landing. Each draft keeps at least one command that runs here, since LAND-002 needs one. An agent check's run (`check_agent.rs`) on a landing rail reads the diff and the report (LAND-013 step 3).
  - As built: `Add checks`, `Add a check…` and `Change them…` are told whether the rail lands (`lands_on_main`). On one that does, their first paragraph is `You choose the checks for a rail on Nodus, a board of Claude Code sessions for one project. A rail is a work queue: a Claude Code session does each ticket on it in its own worktree. This rail lands each ticket on the default branch without a pull request: Nodus brings the ticket's commits up to date with the default branch, runs the rail's checks on them itself, and pushes them only when they pass. So its checks always keep at least one command that runs here, not ciOnly.`; an agent check is judged `by reading the changes and the session's report`; `ci` is `true when the repository runs CI on pushes to the default branch and this rail should follow it after each ticket lands.`; and the checks now end `It follows CI on the default branch after each ticket lands.` when it has `ci`. A rail that doesn't land is asked as before, word for word.
  - The agent check's run was built in part A (`AGENT_LANDING_SYSTEM_PROMPT`).
- **LAND-024** A rail's draft (RAIL-151, `rail_draft.rs`) never sets `lands` by itself. Only the user or a session's explicit `create_rail` does.
  - As built: a draft has no `lands`, and RAIL-182's system prompt gains a paragraph before its last: `A rail can land each ticket on main instead of opening a pull request, but only the user turns that on, never a draft: when the line asks for it, set the rail up as usual, with commands that run here among its checks, and never write a job that pushes to main itself.` Its `processor` line reads `opening a pull request, or landing on main when its rail does; the usual`.
  - Nor does a draft end landing: applied to a rail that lands, it keeps the rail's processor (RAIL-184), so the rail keeps its fresh sessions.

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

As built (T-241):
- **Data.** `BoardTicket.mainCi` is `{ state, commit, run?, jobs, since, rail, note?, fixes }`: `commit` is the commit whose runs count (the landed one, or the later one a superseded run handed over to), `run` the link of the run it went by (the failed one, else the first), `since` when it landed (ms, the board's clock), `rail` the rail it landed on, `note` CHECK-044's `no CI ran on a1b2c3d` or why gh couldn't read it, and `fixes` how often it went back to fix forward. `end_landing` sets it pending as the ticket lands on a rail whose checks have `ci`, keeping `fixes` when the ticket was fixing forward. It's kept as the ticket moves; a copy starts without it; one this version can't read is none. `BoardRail.mainCiFailing` is `{ commit, run?, at }` (`at`: when the failed run began), the footer's state.
- **Following** (`main_ci.rs`). At each step (`follow_main_ci`), each ticket whose `mainCi` is pending gets one follow, apart from the step, and a follow whose ticket is gone or landed again stops. It runs in the project's folder with `GH_REPO` set to `origin`'s repository (and `GH_HOST` off github.com), so other remotes don't matter. At once and every 30 s it asks `gh run list --branch <default> --event push --limit 100 --json …`: push runs only, so a release dispatched on main isn't CI on main. Each workflow's latest run on the followed commit counts. When one of them was cancelled and a later run of its workflow is on another commit, it was superseded: the follow moves to the earliest later commit with runs that comes after it (`git merge-base --is-ancestor`, fetching once when git doesn't know the commit yet). The same happens while the commit has no runs and a later one has. Each counted run's jobs come from `gh run view <id> --json jobs,attempt`. With no runs on it or later after 5 minutes, it's `skipped` (`no CI ran on a1b2c3d`), after 60 minutes since it landed `tooLong`, and `couldntRun` when gh is missing or signed out, or every ask failed for 10 minutes, as CHECK-044, CHECK-046 and CHECK-048 have it. After a restart, it's followed again for what's left of the hour.
- **Reruns** (LAND-032). A run is judged once it's completed. A failed run whose failed jobs were all cancelled without a step, and whose annotations (`gh api repos/{owner}/{repo}/check-runs/<job>/annotations`) say `not acquired by Runner`, is rerun with `gh run rerun <id> --failed` without counting. Any other failure is rerun once: GitHub's attempts, less the free ones, are the reruns spent, so a run already rerun before the app restarted is red at once. A rerun gh refuses is red at once. While the attempt it asked for hasn't shown, the run is pending, its failed jobs `pending` and `reran`. Red, each failed job's last lines are read with `gh run view <id> --job <job> --log-failed` (CHECK-047).
- **Red** (`main_ci_failed`, under the rails' step, saving the failed state in the same change). The failed run's head is the followed commit:
  - another ticket's landed commit: that ticket's own follow sends it back, and nothing else happens;
  - no ticket's (pushed from elsewhere), or the ticket's own once it has left the rail it landed on: the rail's `mainCiFailing` is set, and the brain hears `CI on main failed on d4e5f6a, pushed from elsewhere` (or `…after it landed as a1b2c3d; it has left the rail, so nothing goes back`);
  - the ticket's own, but a ticket landed earlier since main was last green is fixing it forward already: nothing goes back, and the brain hears `CI on main failed after it landed as a1b2c3d, while T-40 fixes it forward`. Two sessions never fix one break; a second break shows in the fixer's next run;
  - the ticket's own, otherwise: `fixes` goes up. Its session on the board gets the retry (status `working`, `tries` = `fixes`, report and reason gone), delivered as RAIL-081's is; with its session gone or archived, it's `waiting` with no worktree, first among its rail's ready tickets (`to_start`), and its fresh session's first prompt has the same words after the brief. The brain hears `CI on main failed after it landed as a1b2c3d, back to fix it forward` (kind `failed`). The third time (`fixes` past 2) it needs the user with `CI on main kept failing after it landed` instead.
- **The words.** The retry opens as RAIL-081's does: `[Nodus] T-41 isn’t finished: CI on main failed after this ticket landed as a1b2c3d:`, then a block per failed job (`test failed (<job link>). Its last lines:` and the fenced lines; with none, `Its workflow run failed (<run link>).`), then `Landed since main was last green: T-40 Import (abc1234), T-41 Export (a1b2c3d). Fix it forward: commit a fix starting from origin/main and call finish_ticket. Nodus lands it as before.` Landed since green are the tickets landed on the same branch after the last one whose CI on main passed, up to this one, oldest first, at most 20.
- **The footer** (`mainCiFailing`) clears once CI on main passes for a ticket of that rail that landed after the failed run began.
- Not covered: a fix that lands sends the ticket along its rail's arrows again, as any landing does.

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

As built (T-242):
- **The default branch's name and the repository's page** come from `rails:origin` (`RailsApi::origin`, `land.rs` `repo_origin`): the branch while `origin/HEAD` names one (RAIL-073's `repository_base`), and `https://<host>/<owner>/<repo>` while `git remote get-url origin` is on GitHub (`Repo::from_remote`). The board asks once a board with rails shows, and again each time a rail's menu opens (`rail_landing.rs`). Until it answers, or without one, the name is the one the board's landings had (`landing::board_branch`: the latest `landed.branch`, else a landing run's `land` step), else `main`. A server's board asks nothing.
- **The menu** (LAND-050). `Ends with`, with the `git-merge` icon and `›` as its hint, sits under `Add checks` (or `What it does…`). The context menu has no submenus, so picking it opens the two endings where the rail's menu was. `Landing on main` that can't be picked is greyed with its words on a line under it (`landing::cant_land`): on a server's board `Rails on a server don’t land on main yet`, on a `session` or `none` rail `Only a rail with a fresh session per ticket lands on main`, and otherwise, with no command that runs here, `Needs checks first`. A pick is `rails:change` with `lands`, through `rail_step`.
- **The sentence** (LAND-051). On a fresh rail the ending part follows `<does>`: `A fresh session builds each ticket and lands it on main, 2 at a time, oldest first.` (`Part::Ends`, `text::ending`). On a rail that doesn't land, it's left out when `<does>` is already about pull requests (`reviews each PR and approves it`), since those tickets come with one; on a landing rail, a last clause of `<does>` saying it opens a pull request is dropped. `session` and `none` rails have no ending part. On a landing rail with `ci`, CHECK-105's `CI is green` (which a landing run never waits for) becomes ` CI on main is followed after each lands.`, `CI on main` a checks part. The checks menu's CI row reads `CI on main` there too, as does the read-only button's tooltip. The lane's explanation is `A work queue: each ticket gets its own Claude session and lands on main.` on a landing rail.
- **State lines** (LAND-052, `landing::state_line`, ahead of TICKET-020's):
  - `Landing…` while the run's `land` step runs.
  - `Waiting to land · after T-42` while the run hasn't begun and another ticket of the board holds the checks turn: its landing run has begun, or its Before line or a command runs. With no one holding it, CHECK-111's line as before.
  - `Conflicts with main · back to its session` while it's working with `conflicts` above 0 and its run ended `conflict` (a retry by the user clears it).
  - `Couldn’t land`, in the waiting colour, while it needs the user after a run that ended `couldntLand`; git's words are under the card's `Land on main` row.
  - `CI on main failed · fixing` while it's working or waiting and `fixing_forward`.
- **The card**. A failed `Up to date with main` or `Land on main` row has its `reason` under it, then its `tail` (the files that conflict, git's last lines) as a command's last lines are. In `Result`, a landed ticket's commit (sha7, monospace, accent) comes before any pull request chips, its tooltip the commit URL (or the full sha with no GitHub page). Beside it, `CI on main` with CHECK-110's marks: the ring while it's followed, `✓`, `✗` (failed or too long, the words then a link to the run), `–` skipped, `⊘` unread; its tooltip says how it stands, with CI's note and the run.
- **The footer** (LAND-053, LAND-014), in place of the counts, which become its tooltip: `Landing T-41…` with the checking ring, ahead of a pause; then, after the restart wait (SRV-227), `CI on main is failing` in the waiting colour, a click opening the failed run; then `Couldn’t land T-41 · End with a pull request instead`, the second part a link that ends the rail's tickets with pull requests again (one ⌘Z step), alone where both don't fit.
- **The driver**: `rails-ui`'s `landing` (`branch`, `web`, each rail's `lands` and footer words, and each landing ticket's `line`, `commit`, `commitUrl` and `mainCi`), and `ends` among the sentence's parts.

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

- Rails on a server's board: checks don't run there yet (CHECK-134), so they don't land either (LAND-002).
- A `session` rail (one session for every ticket) landing.
- Agent checks that judge pictures: on a landing rail they see the diff and the report, not a pull request's pictures.
- Landing on a branch other than the default.
- Edge builds on Windows.
- Testing several tickets together before any lands (a merge queue's batches). The turn lands one at a time, each checked on top of the last.
