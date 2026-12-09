# 28 · Checks

Part A is built (T-207, after 1.0.59); parts B to E aren't yet. **Checks** make a rail's "done" mean something. Before a ticket on a rail counts as done, Nodus runs the rail's own checks itself, instead of taking Claude's word for it, and waits for CI on the ticket's pull request. A check is a **command**, a shell line run in the ticket's worktree (`cargo clippy --workspace --all-targets -- -D warnings`), or an **agent check**, a sentence that a small Claude run judges (`The PR shows the change in light and dark`). Each rail keeps its own list on the board, never in the repository, and Claude fills it in from what the repository says about how it checks its work.

A ticket whose session reports it done becomes `checking`. Nodus runs the rail's setup line, then every command, then the agent checks while it waits for CI. When everything passes, the ticket is done and the rail's arrows act. A check that ran and failed is a failed try: the session gets its second go with the failing output. A check that couldn't run (a command that isn't there, a database that isn't up) isn't the session's fault: Claude fixes the rail's setup line and Nodus runs it again, with no try spent.

This is part 2 of the factory ([`docs/factory.md`](../factory.md)). It was designed with the user over three rounds of mockups on the board, and every choice below was theirs. Two of them weren't the first suggestion: rails have no checks until they get them, and a ticket's own `Done when` lines stay Claude's word.

**Words.** In this spec and in the app, **checks** only ever means a rail's checks: its commands, its agent checks and CI. A ticket's `Done when` lines are its **done-when lines**, which its session reports on as before (RAIL-064). Spec 23 calls them checks in places (`doneWhen` is "the checks that say it's done", RAIL-080's `Checks failed: <checks>`); CHECK-030 renames what the user and Claude read. The code's names (`done_when`, `TicketCheck`, `finish_ticket`'s `checks`) stay.

The spec has five parts, one build ticket each: **(A)** the core (T-207) comes first; **(B)** waiting for CI (T-208), **(C)** agent checks (T-209), **(D)** Claude drafting and fixing checks (T-210) and **(E)** the board's UI (T-211) each build on (A) and not on each other. Two places are shared: `CheckStep`'s states (CHECK-006), which (B) and (C) fill in, and the rail's footer words while Claude works on checks (CHECK-107), which (D) sends and (E) draws. Until (E), a rail gets checks only through `rails:change` (CHECK-007) and tests.

Sources, as planned (new files marked so):
- `crates/nodus-domain/src/rail.rs`: `RailChecks`, `RailCheck`, `CheckKind`; `TicketStatus::Checking`; `BoardTicket.check_run`, `passes`, `start_commit`; `CheckRun`, `CheckStep`, `CheckState`, `CheckEnd`, `CiWait`, `CiPr`, `CiJob`, `CheckPass`; a check's label (CHECK-003).
- `crates/nodus-board/src/rails/checks.rs` (new): the board's side: which checks run for a ticket, starting a ticket's check run, its steps as they change, its end (done, a failed try, needing the user), `Check again`, and changing a rail's checks with a step. Also `text.rs` (the prompt's checks section, the retry's failure block, `TryFailure::RailChecks` and the renamed done-when failure, the sentence's checks part), `order.rs` (`takes_a_place`, `is_ready`), `turns.rs` (`claim_ticket` keeps `start_commit`; a turn's end on a rail with checks), `mod.rs` (`finish_on`), `setup.rs` (a draft's checks, `rail_patch`, `settle_step`), `brain.rs` (what the brain hears).
- `crates/nodus-core/src/rails/checks.rs` (new): running the Before line and the commands, one ticket at a time a project, through the `Runner` (`nodus-platform` `runner.rs`); a check run's order and its end; following runs at each step (CHECK-011, CHECK-026). `rails/ci.rs` (new): waiting for CI, reruns and failed jobs' logs, beside `drawer.rs` (`Repo`, `ask_github`, `ask_server_github`). `rails/engine.rs` (a done turn on a rail with checks becomes `checking`, RAIL-064; `startCommit`), `rails/worktrees.rs` (`GitIn::head`), `rails/mod.rs` (the commands), `rails/tools.rs`.
- Built in part A besides: `nodus-board` `rails/tools.rs` and `rails/create_rail.rs` (CHECK-036), `mention.rs` and `compose.rs` (the status's words), `nodus-tools` `schema.rs` (`create_rail`'s `checks`, CHECK-031's description), `nodus-domain` `nullable.rs` (public, for `RailPatch.checks`), and in `nodus-ui` only `cards/ticket.rs`'s state line and mark (CHECK-034) and `ticket_drag.rs`'s staying put (CHECK-011).
- `crates/nodus-actions/src/check_agent.rs` (new): an agent check's run (part C). `checks_draft.rs` (new): Claude choosing, adding, changing and fixing a rail's checks (part D), beside `rail_draft.rs`, whose schema and system prompt gain checks.
- `crates/nodus-ui/src/board/rail_checks.rs` (new): the checks menu and its fields. Also `cards/rail.rs` (the header's button, the footer), `cards/ticket.rs` (the chip's ring and bar, the card's `Checks` section, `state_line`), `rail_sentence.rs` (the checks part), `menus.rs` (`Add checks`, `Check again`), `history.rs` (`rail_step` with checks), `ticket_drag.rs` (a checking ticket stays), `components/icon.rs` (`ListChecks`, lucide `list-checks`).
- `crates/nodus-wire/src/call.rs`, `lib.rs` (`Hello::features`, `CHECKS`), `crates/nodus-server/src/dispatch.rs` (on a server, CHECK-130…CHECK-135).

## Part A · The core

### Data

- **CHECK-001** `BoardRail` (RAIL-001) gains `checks`: `RailChecks { list, before?, ci?, from? }`, written after `does`. It's left out while the rail has none, and a rail has checks while `list` has a line or `ci` is `true`. A copy of Nodus from before keeps it with the fields it doesn't know (`extra`).
  - `list` is the checks, in the order they run, at most 20 (`A rail holds at most 20 checks`).
  - `before` is the **Before line**: one shell line that sets the worktree up before the commands run, such as `cp .env.example .env && npm ci && docker compose up -d postgres`. Trimmed, its first line, at most 2000 UTF-16 units; left out when empty.
  - `ci` is `true` when the rail waits for CI on the ticket's pull request (part B); left out otherwise.
  - `from` is what Claude read the checks from, in a few words (`.github/workflows/ci.yml and CLAUDE.md`), for the menu's footer (CHECK-101). Its first line, at most 200 units; left out when empty. Only Claude writes it.
  - Nothing is written to the repository.
- **CHECK-002** A line of the list is `RailCheck { id, kind: command|agent, text, name?, ciOnly?, careful?, off? }`:
  - `id` is 8 lowercase hex digits, unique among the rail's checks. It stays as long as the line does, so a tick and a ticket's results follow it.
  - `text` is a command's shell line, at most 1000 units, or an agent check's sentence, at most 300; its first line, trimmed. Two lines of the same kind with the same text aren't kept: the second goes.
  - `name` is a command's short name (`cargo clippy`), at most 40 units, which Claude gives it; left out when it has none (CHECK-003).
  - `ciOnly` is only `true`, and only on a command: it never runs locally, and CI's result counts for it (CHECK-049).
  - `careful` is only `true`, and only on an agent check: it's judged by Sonnet instead of Haiku (CHECK-062).
  - `off` is only `true`: the line is ticked off (CHECK-103). It stays in the list and doesn't run.
- **CHECK-003** A check's **label**, wherever the app names one (the sentence, the card, the user's words for a failure): a command's `name`; without one, the command's first two words that aren't `NAME=value` assignments or `-flags`, or its first three when the second is `run` or `exec` (`npm run lint`, `bun run test`, `cargo test`). An agent check's label is its sentence, cut to 40 units with `…`. CI's is `CI on #93`, the pull request's number (`CI` while it has none).
- **CHECK-004** Which checks run on a rail: its commands that aren't `off` or `ciOnly`, run here; its agent checks that aren't `off`; and CI when `ci` is `true`. A rail with none of these **checks nothing**: its tickets are done as their turns end, as before. A `none` rail (RAIL-069) never checks, since no session reports its tickets done; it keeps any checks it had and doesn't run them.
- **CHECK-005** `TicketStatus` (TICKET-001) gains `checking`: its session has reported it done and Nodus is running its rail's checks. A copy of Nodus from before can't read the status, so it keeps the ticket unread and writes it back as it was (SHAPE-030's lenient records), and doesn't draw it.
- **CHECK-006** `BoardTicket` (TICKET-001) gains, each left out when empty:
  - `startCommit`: the commit its worktree was at when its first try on this rail started (CHECK-017).
  - `checkRun`: its latest run of a rail's checks: `CheckRun { rail, commit?, at, before?, steps, ci?, end?, endedAt? }`.
    - `rail` is the rail whose checks they are, `commit` the worktree's `HEAD` they ran on (left out outside a git repository), `at` when the run began (ms).
    - `before` and `steps` are `CheckStep { id, kind: before|command|agent, label, text, state, ms?, exit?, tail?, reason?, from? }`, `steps` being the commands that run here, then the agent checks, in the rail's order. `state` is `pending`, `running`, `passed`, `failed`, `couldntRun` or `skipped`. `ms` is how long it took (or has taken so far). A command's `exit` is its exit code, and `tail` its last lines once it didn't pass (CHECK-015). An agent check's `reason` is its one sentence (part C). `from` is the name of the rail whose pass it reused (CHECK-016).
    - `ci` is the CI wait (part B): `CiWait { state, since, prs, note? }`, `state` being `pending`, `passed`, `failed`, `skipped`, `tooLong` or `couldntRun`, and each of `prs` `CiPr { url, number, commit?, jobs: [CiJob { name, state, ms?, url?, run?, job?, reran?, tail? }] }`.
    - `end` is `passed`, `failed`, `couldntRun` or `ciTooLong` once it's over, and `endedAt` when.
    - A ticket moving on (RAIL-103), or copied (RAIL-104), loses `startCommit` and `checkRun`, as it loses `tries`.
  - `passes`: what passed on which commit, so later rails reuse it (CHECK-016): `CheckPass { commit, kind: command|agent|ci, text, rail }`, `text` empty for CI. At most 100, oldest dropped first. It's kept wherever the ticket goes, and a copy starts with its original's.
- **CHECK-007** RAIL-006's commands:
  - `rails:change`'s patch takes `checks`: a whole `RailChecks`, or `null` for none. Each line is clipped as CHECK-001 and CHECK-002 say (its first line with words, trimmed and cut; one with no text goes, and so does a second of the same kind and text; `name` only on a command, `ciOnly` only on a command, `careful` only on an agent check). A command with `ciOnly` makes `ci` true, and checks with no line and no `ci` are none. A line keeps the id it comes with when that's 8 lowercase hex digits no earlier line has; else it takes the id of the rail's line with the same kind and text; else a new one. Its `off` is the patch's, so a tick (CHECK-103) and ⌘Z's patch (RAIL-186: `rail_patch` gives `checks` when they differ, `null` when they go; `settle_step` keeps checks changed since) put a rail's checks back as they were, ids and all. More than 20 lines fail with `A rail holds at most 20 checks`, leaving the rail as it was.
  - `rails:check-again { ticketId }` → the ticket (CHECK-025). Until servers run checks it fails on a server's board, without asking the server, with CHECK-134's words.
  - Part D: `rails:draft-checks { railId }` → `{ rail, change }` (CHECK-084) and `rails:change-checks { railId, words, add }` → `{ rail, change }` (CHECK-085, CHECK-086), `change` being the step as RAIL-182's is.
  - Errors: RAIL-006's, `A rail holds at most 20 checks`, and those each item names.

### When a ticket is checked

- **CHECK-010** A ticket's session ends its turn and the turn counts as done (RAIL-064: a report that says `done: true` and no done-when line failed, or RAIL-137's dropped session ending well), on a rail whose checks run (CHECK-004). Instead of being done (RAIL-065), the ticket becomes `checking`:
  - Its report stays, and so do `tries` and its sessions. Its `checkRun` starts anew with every step `pending`.
  - A `fresh` rail's session has its process stopped as RAIL-066 stops one, so no session runs while it's checked. Opening the ticket resumes it. A `session` rail's one session goes on to its next ticket (RAIL-068).
  - Its rail's arrows don't act, and its brain hears nothing yet (RAIL-124).
  - A ticket whose rail checks nothing is done at once, as before. So is a loose ticket run where it is (TICKET-037): it's on no rail.
- **CHECK-011** While a ticket is `checking`:
  - It doesn't take a place in its rail's pace (RAIL-052), so the rail starts its next ticket. A ticket that fails its checks and goes back to its session is `working` again and takes a place again, even when that puts the rail over its pace for a while.
  - It isn't done, so tickets that need it wait (RAIL-050).
  - It can't be moved: lifted, it gives only a little, as a working one does (TICKET-028), with the hint `It’s being checked. Wait for it, or use Mark done.`, and `rails:move-ticket`, `rails:ticket-to-board` and `rails:ticket-to-view` refuse it with those words.
  - Pausing its rail (RAIL-094) or the usage limit (RAIL-090) doesn't stop its checks.
  - `Mark done` (RAIL-084), or a session's `mark_ticket_done` (RAIL-171), stops its checks and makes it done with the report it has. `Delete ticket` (TICKET-025) and deleting its rail stop them too. `Clear finished` (RAIL-033) leaves it. The core stops them at the next step of the rails (RAIL-053): a run whose ticket isn't `checking` on it any more is stopped with what it started, and a step it saves after that is turned away.
  - Its session's turns don't move it: it isn't at work (RAIL-062…RAIL-067), so a `finish_ticket` from it gets `finish_ticket is only for a session working on a ticket`.
- **CHECK-012** A check run goes in this order:
  1. Nodus reads the commit it's checking (`git rev-parse HEAD` in the worktree), and marks the steps it skips or reuses (CHECK-016).
  2. The Before line runs, when there is one and at least one command will run.
  3. The commands run, in the rail's order, every one of them even after one fails, so a second try sees every failure.
  4. When they all passed (or none ran), the agent checks run one after another, in order (part C), while Nodus waits for CI (part B). Nodus starts asking about CI when the run begins, so its jobs and time show while the commands run.
  5. It ends (CHECK-020…CHECK-023).
- **CHECK-013** Where and how a command runs:
  - In the ticket's worktree (`worktree.path`, RAIL-071). A ticket with none runs them where its session worked: a `session` rail's session's folder (RAIL-068), or the project's folder (RAIL-070).
  - Through the user's shell, as `shellCommand(<line>)` (01 PLAT-111): `$SHELL -c` on a Mac, PowerShell on Windows. On a Mac or Linux a `/bin/sh` in front (`/bin/sh -c 'exec 2>&1; exec "$0" "$@"' $SHELL -c <line>`) puts its standard error into its output as it comes, then becomes the user's shell; on Windows its errors follow its output. The environment is `spawnEnv` (PLAT-107: the user's login shell's, as sessions get it) with `NODUS_CHECK=1` and `NODUS_TICKET=T-41` added. Standard input is closed and there's no terminal, so nothing waits for a key.
  - Each command, and the Before line, has 20 minutes. At the limit it's stopped with everything it started (its process tree, as the `Runner`'s timeout stops one).
  - On a server, through its host (CHECK-130).
- **CHECK-014** One ticket's Before line and commands run at a time in a project, so two tickets never fight over the same ports, database or build folder. A ticket that reaches its commands while another ticket of that project runs theirs waits its turn, in the order they became `checking`. Agent checks and CI waits don't wait for each other.
- **CHECK-015** Each step is saved as it changes (`state.json`, `ev:board-changed`), so the board shows the run as it goes: `running` as it starts, its `ms` every 5 s while it runs, and how it went. A passed command keeps its time and exit code. A failed command, or one that couldn't run, also keeps its exit code and its last 40 lines of output, standard output and error together as they came (CHECK-013): escape codes taken out, a line rewritten with `\r` kept as it ended, trailing spaces and empty last lines dropped, each line cut to 300 units, at most 8000 units (the oldest lines go first). A command stopped at the limit has no exit code, and its words are `stopped after 20 minutes`; one a signal stopped otherwise has 128 and the signal's number, as a shell says it.
- **CHECK-016** What isn't run again:
  - **Reused.** A command or an agent check whose `text` already passed on this same commit, on any rail, isn't run: it's `passed`, with the rail it passed on as `from` and no time. So is CI on a commit whose CI passed (part B). So Release reuses Building's results, and a ticket whose next rail has the same commands runs none of them.
  - **No commits.** A ticket whose worktree is still at its `startCommit` made no commits on this rail: its commands and agent checks are `skipped`, with `no commits on this rail` as their `reason`. The Before line doesn't run. CI is still waited for (part B), which is quick on a commit that passed before.
  - The Before step is `skipped` whenever no command is left to run (with `no commits on this rail` as its `reason` when every step was skipped for that).
  - A ticket outside a git repository (RAIL-070) has no commit: nothing is reused or skipped.
- **CHECK-017** `startCommit` is the `HEAD` of the folder its checks run in (CHECK-013) when the ticket's first try on a rail whose checks run starts, kept for later tries on that rail and dropped when it moves on: read by the core after `claim_ticket` (RAIL-053), once a fresh ticket's worktree is made and before its session starts, or once a rail's one session has it. A ticket on a rail that checks nothing then gets none, and its commands run whatever it committed.

### How a run ends

- **CHECK-020** Ran or couldn't run. A command **couldn't run** when its exit code is 126 or 127 (not found, or not a program), when its shell couldn't start at all (its `tail` is why), or when the Before line failed (a code other than 0, or stopped at its limit): then no command runs, each is `couldntRun`, and the Before step is `failed` and keeps its output. Any other code but 0, or the 20-minute limit, means the command ran and **failed**. Part C says when an agent check couldn't run, and part B when CI couldn't be read; part D adds Claude reading a failed command's output for missing setup (CHECK-088).
- **CHECK-021** A run with a check that couldn't run ends there (`couldntRun`): once the commands are done, without agent checks or CI. The ticket needs the user and no try is spent. Its `reason` is `Checks couldn’t run: <labels, joined by ", ">`, or `Checks couldn’t run: the Before line failed`. Its card shows each one's output (CHECK-110), and its rail's brain hears it needs the user (RAIL-124). Part D first tries to fix the Before line (CHECK-088). A check that couldn't run outweighs one that failed: the setup is the user's to fix before the session spends a try.
- **CHECK-022** A run with a check that failed ends `failed` once the commands are done (or, for an agent check or CI, once that check fails): a failed try (RAIL-080), handled as any (RAIL-081, RAIL-082, RAIL-126). When a command failed, the agent checks don't run and CI isn't waited for, but CI jobs that had already failed by then are in the failure, without a rerun. The user's words are `Checks failed: <labels, joined by ", ">` (`Checks failed: cargo clippy`, `Checks failed: cargo clippy, CI on #93`), up to 300 units; Claude's are CHECK-024's.
- **CHECK-023** A run where every check passed (or was skipped or reused) ends `passed`. The ticket is done as RAIL-065 says, from its report. Each check that ran and passed joins `passes` with this commit and rail. Then its rail's arrows act (RAIL-100), and its brain hears it's done.
- **CHECK-024** A failed try from the checks gets RAIL-081's one more go, delivered into its session (resumed when it isn't running):
  - `[Nodus] T-41 isn’t finished: the rail’s checks failed: <labels, joined by ", ">. Have one more go: fix what failed, run the rail’s checks again, check each “done when” again, then call finish_ticket.`
  - Then a blank line and a block a failed check, blank lines between them:
    - a command: `` `<command>` failed with exit code <exit> after <time>. Its last lines: ``, or `` `<command>` was stopped after 20 minutes. Its last lines: ``, then the lines in a fenced block, its fence a backtick longer than any run of backticks in them (at least three); one that printed nothing ends `` It printed nothing. `` instead;
    - an agent check: `A fresh Claude checked “<sentence>” and says: <reason>`;
    - CI, part B's (CHECK-047).
  - On a rail with a brain, the brain's `retry_ticket` (RAIL-134) sends the same, with `\n\nThe rail’s brain says: <note>` at the end.
  - The user's `Retry` (RAIL-084) after its checks failed (its `checkRun` on this rail ended `failed` and its reason is `Checks failed: …`) says `Run the rail’s checks, check each “done when” again, then call finish_ticket.` in place of `Check each “done when” again, then call finish_ticket.`, followed by the same blocks, then the user's note.
  - The blocks are written from the ticket's `checkRun` on the rail it's on. A ticket that failed before it had one (its reason is an older `Checks failed: …`, CHECK-030) gets the reason alone.
  - Times read `45s`, `1m 12s` (under 10 minutes), `12m` (under an hour) and `1h 5m`.
- **CHECK-025** `Check again` (`rails:check-again`) runs a ticket's checks again from the start, with no try spent and its `tries` as they are. It's for a ticket on a rail whose checks run that needs the user, whose `checkRun` on that rail ended other than `passed`, and whose reason is still its checks' (`Checks failed: …`, `Checks couldn’t run: …`): one whose checks couldn't run, whose CI took too long, or that failed its checks on its second try. The ticket is `checking` with a new `checkRun`, and it waits for the step under way. Errors: `That ticket is gone`, and `Only a ticket that needs you after its checks can be checked again`.
- **CHECK-026** A ticket found `checking` with no run under way (the app quit or crashed meanwhile; quitting stops every run) has its checks run again from the start at the next step (RAIL-053), with no try spent, as its rail's checks are now: a rail that checks nothing now has it done at once, and its arrows act. The CI wait's 60 minutes start again.

### Done-when lines, in words

- **CHECK-030** RAIL-080's failure for a done-when line its session reported failed is reworded, so "checks" only means a rail's checks:
  - For Claude: `you said these “done when” lines failed: <lines, joined by "; ">` (was `these checks failed: …`).
  - For the user: `Done when not met: <lines, joined by "; ">` (was `Checks failed: …`). `Not done: <summary>` stays the words for a report that says `done: false`.
  - `TryFailure::from_reason` (RAIL-134) reads both new reasons, `Checks failed: <labels>` as the rail's checks failing, and a reason kept from before Checks (`Checks failed: <lines>`) as that too, so a brain can still retry it.
- **CHECK-031** RAIL-061's last sentence says `and how each “done when” went` in place of `and how each check went`, and `finish_ticket`'s description (RAIL-133) `and how each "done when" line went` in place of `and how each check went`, in the straight quotes the rest of that description uses. Its input keeps its name, `checks`.

### The ticket's prompt

- **CHECK-032** RAIL-061's first prompt gains a section after `On this rail: <job>`, while the rail's checks run (CHECK-004), so the session runs them before `finish_ticket` and fewer tries fail. Its lines, `ciOnly` commands only when the rail waits for CI:
  - `Before it’s done, Nodus runs this rail’s checks itself:`
  - `- First, to set up: <before>`, with a Before line;
  - `- <command>`, a line a command that runs here;
  - `- <command> (CI runs this one; don’t run it here)`, a line a `ciOnly` command;
  - `- A fresh Claude checks: <sentence>`, a line an agent check;
  - `- CI on your pull request passes, so push every commit.`, when it waits for CI;
  - `Run the commands yourself and fix what fails before you call finish_ticket.`, or `Make sure of these before you call finish_ticket.` when no command runs here.
- **CHECK-033** RAIL-081's retry for any other failure, and RAIL-084's `Retry`, on a rail whose checks run, say `check each “done when” again and run the rail’s checks` where they say `check each “done when” again`.

### On the board, until part E

- **CHECK-034** Until part E, a `checking` ticket is drawn as a working one (RAIL-045), its card's state says `Checking`, and the rail's footer counts it as running (`FooterCounts` counts it apart, as `checking`, for part E). So does a rail mention's count (16 CHAT-057). `list_rails` (RAIL-131) gives its status as `checking`, and so does a selection's context (26 ASK-008). Lifted, it stays put as a working one does, with CHECK-011's hint.
- **CHECK-035** Until parts B and C are built, a run leaves out agent checks and CI: a rail keeps its agent checks, `ciOnly` commands and `ci`, and doesn't run them, its prompt doesn't list them (CHECK-032), and a rail whose only checks are those checks nothing (CHECK-004). Its runs have no agent steps and no `ci`.
- **CHECK-036** `list_rails` (RAIL-131) gives a rail's checks, while it has some, as `checks: { before?, commands: [<line>], ci_only?: [<line>], agent_checks?: [<sentence>], ci?: true }`, lines ticked off left out; its description says `with their checks and tickets`. `create_rail` (RAIL-151) takes `checks: { before?, commands?: [<line>] }`, kept as `rails:change` keeps them (CHECK-007), with new ids; with no command there are none. Its errors: `checks must be {"before": …, "commands": […]}: what Nodus runs in each ticket’s worktree before it’s done`, `checks.before must be a string: one shell line that sets the worktree up`, `checks.commands must be a list of shell lines, such as ["cargo test"]` and `A rail holds at most 20 checks`. Its description gains `checks are the commands Nodus runs before a ticket on it is done.` after `moved or copied.`, and `checks`'s: `What Nodus runs itself in each ticket’s worktree before the ticket counts as done; a command that fails sends the ticket back to its session. Give them for a rail whose tickets change code, taken from how the project checks its work (its CLAUDE.md, CI workflows, package scripts). Leave it out for a rail that reviews, triages or writes notes.` The tools' names and `BOARD_TOOL_RULES` don't change.

## Part B · Waiting for CI

- **CHECK-040** CI is the checks GitHub reports on the head commit of the ticket's pull requests: check runs and commit statuses together, as the card drawer reads them (19 DRAWER-010, DRAWER-015). The ticket's pull requests are RAIL-065's: its report's `prs`, its `results.prs`, and those its sessions' cards keep, each once. Open, draft and merged ones count; closed ones don't.
  - A ticket with none, whose branch has no commits its base doesn't (`git rev-list --count <base>..HEAD` is 0), changed nothing: CI is `skipped` (`no pull request and no changes`).
  - A ticket with none that has commits fails CI (its label is `CI`): Claude's words `There’s no pull request for CI to run on. Open one with gh pr create.`
- **CHECK-041** CI is read on the commit Nodus checks (CHECK-012). A pull request whose head (`headRefOid`) is still another commit 60 s after the run began fails CI: Claude's words `CI on #93 ran on <7 digits>, but your branch is at <7 digits>. Push it.`
- **CHECK-042** Nodus asks GitHub through the user's `gh` (`gh api graphql --hostname <host>`, as DRAWER-014 does) when the run begins and every 30 s until CI is over: for each pull request, `headRefOid` and `commits(last: 1) { nodes { commit { oid statusCheckRollup { state contexts(first: 100) { nodes { __typename ... on CheckRun { databaseId name status conclusion startedAt completedAt detailsUrl checkSuite { workflowRun { databaseId } } } ... on StatusContext { context state targetUrl createdAt } } } } } } }`. The drawer's own look every two minutes doesn't change.
- **CHECK-043** A job's state:
  - A check run is `passed` for `SUCCESS`, `NEUTRAL` and `SKIPPED`; `failed` for `FAILURE`, `TIMED_OUT`, `CANCELLED`, `ACTION_REQUIRED`, `STARTUP_FAILURE` and `STALE`; and `pending` while its status isn't `COMPLETED`.
  - A status is `passed` for `SUCCESS`, `failed` for `FAILURE` and `ERROR`, and `pending` for `PENDING` and `EXPECTED`.
  - A job's `ms` is from its start to its end, or to now while it runs.
  - CI is `passed` once every job of every pull request passed, and `failed` once a job failed for good (CHECK-045).
- **CHECK-044** A commit with no jobs at all 5 minutes after the run began has no CI that runs on it (a workflow filtered by paths, or none): CI is `passed`, with the note `no CI ran on <7 digits>`.
- **CHECK-045** A failed job from GitHub Actions (a check run with a workflow run) is rerun once before it counts, for flakes: `gh run rerun <run> --failed` in the worktree, once a workflow run on this commit. Its row says `rerunning`, and the wait goes on. A rerun job that fails again counts, and so does a failed status or another app's check run, at once. A rerun `gh` refuses counts the job at once.
- **CHECK-046** Nodus waits at most 60 minutes from when the run began, reruns included. Then the run ends `ciTooLong`: the ticket needs the user with `CI on #93 took over 60 minutes`, and no try is spent. `Check again` waits anew (CHECK-025).
- **CHECK-047** A failed job's last 40 lines, for the session: `gh run view <run> --job <job> --log-failed`, each line's leading job, step and time columns taken out, kept as CHECK-015 keeps a command's (`tail`). A job with no log (a status, another app's check) has its link only. The block for the second try (CHECK-024) is `CI on #93 failed: <job name> (<url>). Its last lines:` and the lines in a fenced block, or the first line alone.
- **CHECK-048** CI that can't be read (`gh` missing or signed out, a project whose `origin` isn't on GitHub, or GitHub failing every ask for 10 minutes) couldn't run: the run ends `couldntRun` and the ticket needs the user with `Checks couldn’t run: CI couldn’t be read: <why>`. No try is spent.
- **CHECK-049** A `ciOnly` command doesn't run here. On a rail that waits for CI, its state is CI's, and a CI failure names the job, not the command. On a rail that doesn't wait for CI it doesn't count.
- **CHECK-050** CI that passed joins `passes` (`kind: ci`) with the commit, so the next rail's wait on the same commit passes at once (CHECK-016).

## Part C · Agent checks

- **CHECK-060** An agent check runs after the commands pass, one after another in the rail's order, while Nodus waits for CI (CHECK-012). It's skipped when the ticket made no commits on the rail, and reused when its sentence passed on this commit (CHECK-016).
- **CHECK-061** Before the run, Nodus gathers the pull request: `gh pr view <url> --json number,title,url,body,comments,reviews` for the ticket's latest pull request (CHECK-040), and its pictures. A picture is a link in the description, a comment or a review, written as `![…](<url>)` or `<img src="<url>">`, on GitHub's own hosts (`github.com/user-attachments/…`, `*.githubusercontent.com`). At most 10, each at most 10 MB, are downloaded with the user's GitHub token (`gh auth token`) into a folder of their own under the app's temporary folder, which goes once the check is over. A ticket with no pull request has none of this.
- **CHECK-062** The run is a headless `claude -p` in the ticket's worktree that may only read, as ACT-021 runs one, with:
  - `--model haiku` and thinking off (`--settings {"alwaysThinkingEnabled":false}`), or for a check marked `careful`, `--model sonnet --effort medium`;
  - `--tools Read,Glob,Grep,Bash --allowedTools Read,Glob,Grep,Bash(git diff:*),Bash(git log:*),Bash(git show:*),Bash(gh pr view:*),Bash(gh pr diff:*) --permission-mode dontAsk`, so anything else it tries is refused;
  - `--add-dir <the pictures' folder>` when there are pictures;
  - `--strict-mcp-config --no-session-persistence --json-schema <schema> --output-format json --append-system-prompt <system prompt> <prompt>`;
  - ACT-023's environment, in the worktree, and a 2-minute timeout.
- **CHECK-063** Its system prompt: `You judge one check on a piece of work for Nodus, a board of Claude Code sessions. A Claude Code session did a ticket in this worktree and opened a pull request. Judge the check you're given, and only that, from what you can read: the changes against the ticket's base (git diff), the files, and the pull request (gh pr view, gh pr diff) with its pictures. Don't change anything.` A blank line, then `Answer passed true only when the work clearly meets the check; when you can't tell, it doesn't. Give the reason in one sentence that the session that did the work can act on.`
- **CHECK-064** Its prompt, sections a blank line apart:
  - `The check: <sentence>`
  - `The ticket, T-41: <title>`, a line break and its brief, cut to 4000 units.
  - `Its base is <base>: see its changes with git diff <base>...HEAD.`, `<base>` being `origin/<worktree.base>` when the remote has it, else `worktree.base`. Outside a worktree, `Its changes are the commits since <startCommit>.`.
  - `Its pull request: <url>`, then `Its description and comments:` and their words (each comment as `<login>: <words>`), cut to 8000 units; with pictures, `Pictures from them are in <folder>: <file names, joined by ", ">.`, and `<n> more couldn’t be downloaded.` when some failed. With none: `It has no pull request.`
- **CHECK-065** The answer's schema is `{"type":"object","properties":{"passed":{"type":"boolean"},"reason":{"type":"string"}},"required":["passed","reason"],"additionalProperties":false}`. Only `true` passes. `reason` is its first line, trimmed, at most 300 units, and kept on the step. A failed one makes the run end `failed` (CHECK-022), with the block `A fresh Claude checked “<sentence>” and says: <reason>`.
- **CHECK-066** An agent check **couldn't run** when its run erred, timed out, or answered with nothing that fits the schema (ACT-026, ACT-027). It's run once more at once, with no try spent. When it can't run again, the run ends `couldntRun` (CHECK-021), with the run's words as its `reason`.

## Part D · Claude drafting and fixing checks

### What Claude writes

- **CHECK-080** Claude's checks, wherever Claude writes them, are `C`: `{"type":"object","properties":{"before":{"type":"string"},"checks":{"type":"array","items":K},"ci":{"type":"boolean"},"from":{"type":"string"}},"required":["before","checks","ci","from"],"additionalProperties":false}`, where one check `K` is `{"type":"object","properties":{"kind":{"type":"string","enum":["command","agent"]},"name":{"type":"string"},"text":{"type":"string"},"ciOnly":{"type":"boolean"},"careful":{"type":"boolean"}},"required":["kind","name","text","ciOnly","careful"],"additionalProperties":false}`, each written out where it's used, with no `$ref`.
- **CHECK-081** It's read leniently and clipped to what a rail keeps (CHECK-001, CHECK-002):
  - a `kind` other than `agent` is `command`; a check with no text after trimming is dropped; the same kind and text twice keeps the first; the first 20 are kept;
  - `name` is kept for a command only; `ciOnly` only on a command, `careful` only on an agent check, each only when `true`;
  - `before` and `from` are their first lines; `ci` only when `true`, and `true` when a command is `ciOnly`;
  - a line whose kind and text a rail's line already has keeps that line's id and its `off`; the others get new ids.
- **CHECK-082** Claude reads the repository to fill the list in: `CLAUDE.md`, `AGENTS.md`, the CI workflow files (`.github/workflows/*.yml`), the package scripts (`package.json`, `Makefile`, `Cargo.toml`, `justfile` and the like), and what they point to. It runs nothing: every run in this part may only read the repository (ACT-021's tools).

### A rail's draft

- **CHECK-083** RAIL-182's draft gains checks. A rail it sets up whose tickets change code (it builds or fixes them) gets checks; one that reviews, triages, releases or writes notes gets none.
  - Each rail of RAIL-183's answer (`R`) gains `checks`, a `C` (CHECK-080), among its properties and in its `required`.
  - The system prompt's list gains a last line: `- checks: what Nodus runs before a ticket on this rail counts as done. For a rail whose tickets change code (building, fixing): before, one shell line that sets the worktree up, such as installing packages or starting a database, empty when nothing's needed; checks, each a command (a shell line run in the ticket's worktree, such as the project's format, lint, build and test commands as it really runs them, never a watch mode or anything that waits for input) or an agent (a sentence a fresh Claude judges by reading the changes and the pull request), with name a short name for a command, ciOnly for a command that only runs in CI, and careful for an agent check that needs a closer look; ci, true when the repository runs CI on pull requests; from, the files you read them from, in a few words. For a rail that reviews, triages, releases or writes notes: before and from empty, no checks, ci false.`
  - Its last paragraph becomes `You can read the repository to see how the project builds, tests, reviews and ships (CLAUDE.md, AGENTS.md, the CI workflows and the package scripts say how it checks its work), but be quick about it.`
  - Applying it (RAIL-184): a rail with no checks takes the draft's, clipped (CHECK-081); one that has checks keeps its own. The rails a draft makes take theirs. Checks are one of the settings RAIL-186's step puts back and brings again, and one the user changed since stays.
- **CHECK-084** `Add checks`, in a rail's menu while it has none (CHECK-106), sends `rails:draft-checks`: Claude picks checks for that rail, and the core applies them at once, with nothing to confirm.
  - The run is a quick headless `claude -p` on Sonnet that may only read, as RAIL-182's (ACT-021…ACT-024's arguments, environment and 2-minute timeout), answering with `C`.
  - Its system prompt: `You choose the checks for a rail on Nodus, a board of Claude Code sessions for one project. A rail is a work queue: a Claude Code session does each ticket on it in its own worktree and opens a pull request. Before a ticket counts as done, Nodus runs the rail's checks itself.` A blank line, `Write:` and the lines `- before: one shell line that sets the worktree up before the commands, such as installing packages or starting a database. Empty when nothing's needed.`, `- checks: each a command (a shell line run in the ticket's worktree, as the project really runs it, never a watch mode or anything that waits for input) or an agent (a sentence a fresh Claude judges by reading the changes and the pull request), with name a short name for a command, ciOnly for a command that only runs in CI, and careful for an agent check that needs a closer look.`, `- ci: true when the repository runs CI on pull requests and this rail should wait for it.` and `- from: the files you read them from, in a few words.` A blank line, then `Choose what fits the rail's job: a rail that builds or fixes code runs the project's format, lint, build and test commands; a rail that reviews might only wait for CI, or have one agent check. Take the commands from CLAUDE.md, AGENTS.md, the CI workflows and the package scripts. Be quick: read only what you need.`
  - Its prompt: `Choose the checks for the rail “<name>”.`, then a blank line and its line as RAIL-180 writes one (`- <name>: <who>, …`), `Its tickets come from: <names>.` and `Its arrows lead to: <names>.` as RAIL-182's prompt has them.
  - An answer with no check and no `ci` fails with `Claude found no checks for “<name>”`.
- **CHECK-085** `Add a check…` (CHECK-102) sends `rails:change-checks { railId, words, add: true }`: Claude decides whether the words are a command or an agent check, and whether it's careful or CI only.
  - The run is CHECK-084's, answering `{"type":"object","properties":{"check":K,"before":{"type":"string"}},"required":["check","before"],"additionalProperties":false}`: the check, and the whole Before line, changed only when the new check needs more setup.
  - Its system prompt is CHECK-084's first paragraph, then `The user wrote a check to add, in words. Write it as one check, as it should run in this repository, and the Before line, as it is unless the new check needs more set up.` and CHECK-084's `- checks:` line.
  - Its prompt: `Add a check to the rail “<name>”. The user wrote:`, a blank line and the words, then a blank line and `Its checks now:` with a line each (`- command: <text>`, `- command, CI only: <text>`, `- agent: <sentence>`, `- agent, careful: <sentence>`), and `Before: <before>` when it has one.
  - The check goes at the end of the list. A check the list has already isn't added twice (`It has that check already`).
- **CHECK-086** `Change them…` (CHECK-102) sends `rails:change-checks { railId, words, add: false }`: Claude changes the list from a sentence (`e2e tests in CI only`, `drop the agent checks`, `start redis first`).
  - The run is CHECK-084's, answering with `C`: the whole list as it should be.
  - Its system prompt is CHECK-084's, with `The user wrote how to change the rail's checks. Write them all as they should be: change only what the user asks for, and keep every other line as it is.` after its first paragraph.
  - Its prompt: `Change the checks of the rail “<name>”. The user wrote:`, a blank line and the words, then CHECK-085's `Its checks now:` lines.
  - An answer with no check and no `ci` removes them all, as `No checks` does.
- **CHECK-087** Applying Claude's checks (CHECK-083…CHECK-086, CHECK-088), the core changes the rail's `checks` at once, saves the board once and steps the rails (RAIL-053).
  - It's one step of the board's history (09 BOARD-191, RAIL-186: `rail_step`), the user's, which ⌘Z takes back and ⇧⌘Z makes again. The answer carries it as `change`, as RAIL-182's does.
  - The rail glows in Claude's colour as a draft's does (RAIL-177, 09 BOARD-196).
  - A field the user changed while the run went keeps the user's value (RAIL-184): the core compares the rail's checks with how they were when the run began, line by line.
  - A rail has one of these runs at a time; while it goes, its footer says what Claude is doing (CHECK-107).
  - Errors, each leaving the rail as it was, shown in the board's toast: `That rail is gone`; `Say what to check`; `Its checks are being changed already`; `Claude couldn’t choose checks: <why>` (`Claude couldn’t change the checks: <why>` for `rails:change-checks`), `<why>` as ACT-027 has it; `Choosing checks took too long` (`Changing the checks took too long`); `Claude’s answer wasn’t a check`; CHECK-084's and CHECK-085's own; `A rail holds at most 20 checks`.

### Fixing the setup

- **CHECK-088** When a run's commands are done and one failed or couldn't run (CHECK-020), a quick Claude run reads their output and the repository and decides which of them didn't pass for want of setup, and changes the rail's Before line to set it up. The ticket's state says `Checking · fixing the setup` meanwhile.
  - The run is CHECK-084's (Sonnet, read-only, 2 minutes) in the ticket's worktree, answering `{"type":"object","properties":{"setup":{"type":"array","items":{"type":"string"}},"before":{"type":"string"},"why":{"type":"string"}},"required":["setup","before","why"],"additionalProperties":false}`.
  - Its system prompt: `You fix the setup a rail on Nodus runs before its checks. Nodus runs a rail's checks itself in a ticket's worktree: first its Before line, one shell line that sets things up, then its commands. Some of them didn't pass. Decide which didn't pass because something they need isn't there (a database or another service that isn't running, a .env file, packages that aren't installed, a tool that isn't on the PATH) rather than because of the code. For those, write the Before line that sets it up, as one shell line that keeps what the current one does that's still needed.` A blank line, `Write:`, then `- setup: the names of the commands that didn't pass for want of setup, as they're given. Empty when they failed because of the code.`, `- before: the whole new Before line; the current one when setup is empty.` and `- why: one sentence on what was missing.` A blank line, then `You can read the repository (its README, CLAUDE.md, AGENTS.md, CI workflows, docker compose files, package scripts and .env examples) to see how it's set up, but be quick about it.`
  - Its prompt: `The rail “<name>”. Its Before line: <before>` (`It has no Before line.`), a blank line, then a block each: `The Before line failed with exit code <exit>. Its last lines:` or `` <label>: `<command>` failed with exit code <exit>. Its last lines: `` (`couldn’t start (exit code <exit>)` for one that couldn't run, `was stopped after 20 minutes` at the limit), each followed by the lines in a fenced block.
  - With `setup` empty, the run ends as it would have (CHECK-021, CHECK-022). So does a run whose answer fails or times out: nothing is said.
  - With `setup` naming commands and a `before` that isn't the rail's, the Before line is applied as CHECK-087 says, glowing, as one step for ⌘Z. Then Nodus runs the new Before line and those commands again, and those that couldn't run, with no try spent. A named command that still doesn't pass couldn't run (CHECK-021), with its new output. The rest keep their results.
  - With `setup` naming commands but no new Before line, those commands couldn't run.
  - It runs at most once a run. On a server, CHECK-133 says whose step it is.

## Part E · On the board

### The rail

- **CHECK-100** While a rail has checks and works its tickets with a session (not `none`), its header line (RAIL-022) gets ` · ` and the **checks button** after the pace button: `<n> checks` (`1 check`), `n` being the lines ticked on plus CI when it's on, or `Checks off` with none on, then a 10-unit `ChevronDown`, 12/16 `text_secondary`, `text_primary` under the pointer. A press opens the checks menu (CHECK-101) under it. Where the line doesn't fit the lane, it reads `✓ <n>`.
- **CHECK-101** The **checks menu**, 320 px wide, in the style of the board's menus, at screen size:
  - `Checks for “<rail>”` (11/14, `text_tertiary`), a heading that can't be picked.
  - With a Before line, a row that can't be picked: `Before` (11/14, `text_tertiary`) and the line (11/14 mono, `text_secondary`), on one line cut with `…`, the whole line its tooltip.
  - A row a check, in the list's order, `✓` in its check slot while it's on: a command's text in 12/16 mono, one line cut with `…`, the whole command its tooltip; an agent check as `✦` (Claude's sparkle, 12 units) and its sentence, 13/18, up to two lines. A hint at the row's right says `CI only` or `careful` (11/14, `text_tertiary`). A `ciOnly` command on a rail that doesn't wait for CI is drawn at 50%, with the tooltip `Runs in CI only, and this rail doesn’t wait for CI`.
  - A separator, then `CI on the pull request`, `✓` while `ci` is on.
  - A separator, then `Add a check…` (`Plus`), `Change them…` (`Sparkles`) and `No checks` (`Trash2`).
  - A footer, 11/14 `text_tertiary`, wrapping: `Kept on this rail, not in the repository.`, and ` Claude read them from <from>.` when it has a `from`.
  - ↑, ↓ and Return pick as in the board's other menus. Esc, or a press outside it, closes it.
- **CHECK-102** `Add a check…` and `Change them…` turn the menu's last rows into a one-line field in the same panel, which has the keyboard, as RAIL-191's `Describe it…` does: placeholder `A command, or what to check in words` (`Add a check…`) or `What to change, like “e2e tests in CI only”` (`Change them…`), at most 300 units. Return with words sends `rails:change-checks` (CHECK-085, CHECK-086) and closes the menu; Claude's work shows in the rail's footer (CHECK-107). Empty, Return does nothing. Esc puts the rows back.
- **CHECK-103** A press on a check's row, or on `CI on the pull request`, ticks it off or on at once (`rails:change` with `checks`), and the menu stays open. `No checks` takes all of them away (`rails:change` with `checks: null`) and closes the menu: the button goes, and `Add checks` is back in the rail's menu. Each is a step for ⌘Z (RAIL-186, `rail_step`). A ticket already checking keeps the checks its run began with.
- **CHECK-104** Claude's checks landing (CHECK-087) glow on the rail. When the checks menu is open, it's drawn again with them, and the rows that came in ease in out of a blur, as MOTION-034's words do.
- **CHECK-105** The rail's sentence (RAIL-187, RAIL-188) gains a sentence after **Who works them**, while its checks run (CHECK-004): `It’s done once <parts>.`, its parts joined by `, ` and ` and ` (the last):
  - the commands that run here: `<cargo fmt, clippy and test> pass in its worktree` (`<cargo test> passes in its worktree`), their labels joined as above. A label leaves out the words it starts with that the label before it starts with too, as long as a word is left, so `cargo fmt`, `cargo clippy`, `cargo test` read `cargo fmt, clippy and test`. After four, `and <n> more`;
  - the agent checks: `<Claude’s check> passes` (`<Claude’s 2 checks> pass`);
  - CI: `<CI> is green`.
  - For example: `A fresh session builds each ticket, 1 at a time, oldest first. It’s done once cargo fmt, clippy and test pass in its worktree and CI is green. Then they move to Release.`
  - Each part is a menu, drawn as RAIL-189's parts are, which opens the checks menu under it.
- **CHECK-106** The rail's menu (RAIL-030) has `Add checks` (`ListChecks`, lucide `list-checks`) after `What it does…`, while the rail has no checks and works its tickets with a session (not `none`). It sends `rails:draft-checks` (CHECK-084).
- **CHECK-107** The rail's footer (RAIL-025):
  - counts ` · <C> checking` after ` · <K> running`, when C > 0. Shortened, it goes after ` · <J> waiting` and before ` · <K> running`;
  - while a run of part D goes on the rail, shows Claude's look in place of its line: the twinkling sparkle (12 units) and `Choosing checks…`, `Adding a check…`, `Changing the checks…` or `Fixing the setup…`, with the light passing through it (15 MOTION-001), the counts as its tooltip.

### The ticket

- **CHECK-108** A `checking` ticket's status mark (RAIL-045) is a hollow ring: a 7-unit circle with a 1.5-unit edge in `status_working`, breathing as a working dot does.
- **CHECK-109** Along a checking ticket's chip's bottom runs the **checks bar**: 2 units tall, 3 above the chip's bottom edge, from 8 in on the left to 8 in on the right, with round ends. It has one segment a check of the run, 2 apart and as wide as each other: the commands that run here, then the agent checks, then CI. A segment is `border_strong` while pending, `accent` while running (breathing as the ring does), `status_done` once passed, `status_waiting` once failed, `status_waiting` at 45% when it couldn't run, and `status_done` at 45% when skipped. The bar stays while the ticket needs the user after a run that didn't pass (CHECK-021, CHECK-022, CHECK-046), and goes when it works again or is done.
- **CHECK-110** The ticket's card (TICKET-020) gets a `Checks` section after `Done when`, while the ticket has a `checkRun` from its rail:
  - With a Before line, a first row `Before`, then a row a step, then `CI on #93`.
  - A row is its mark (`○` pending in `text_tertiary`, the ring of CHECK-108 in `accent` while running, `✓` in `status_done`, `✗` in `status_waiting`, `⊘` in `status_waiting` when it couldn't run, `–` in `text_tertiary` when skipped), its label (a command's text in 12/16 mono, one line cut with `…`, the whole command its tooltip; an agent check `✦` and its sentence, 12/16, up to two lines), and at its right its time (11/14, tabular figures, `text_tertiary`), counting while it runs. A reused one says `on “<rail>”` there.
  - Under a command that failed or couldn't run, its last 8 lines (10/13 mono, `text_secondary`, on `bg_sunken` with 6-unit corners, 6 in, each cut with `…`), the 40 kept as its tooltip.
  - Under an agent check that's done, its reason (12/16, `text_secondary`).
  - Skipped steps are one line, `Skipped: no commits on this rail` (12/16, `text_tertiary`).
  - `CI on #93`'s row has CI's mark and time since the run began; a click opens the pull request's checks (`<url>/checks`, `open_url`). Under it, a row a job, failed first, then running, pending and passed, each with its mark, name and time, `rerunning` as its hint while rerun: at most 6, then `+<n> more`. A note (CHECK-040, CHECK-044) is a line under it. A failed job's last lines show as a command's do.
  - The card's height is still at most 420; what doesn't fit is cut.
- **CHECK-111** The card's state line (TICKET-020) for a `checking` ticket, with its status mark:
  - `Checking · getting ready` while the Before line runs;
  - `Checking · waiting for T-40’s checks` while another ticket's commands run (CHECK-014);
  - `Checking · <label> · <i> of <n>` while a command or an agent check runs, `n` being those that run here;
  - `Checking · fixing the setup` (CHECK-088);
  - `Checking · CI on #93 · 12m` while only CI is left, the time since the run began.
  A ticket that needs the user after its checks says `Needs you: <reason>` as any (`Needs you: Checks failed: cargo clippy`).
- **CHECK-112** A ticket's menu (TICKET-022) has `Check again` (`RotateCw`) after `Retry with a note…` while CHECK-025 allows it, and `Mark done` while it's checking.

### A read-only board

- **CHECK-113** A read-only board (18 SRV-028, RAIL-194) draws the checks button as plain words with no chevron, the checks as its tooltip (a line each), and the sentence's checks part with no underline and no menu. Its rails' menus have no `Add checks`, its tickets' no `Check again`. Bars and cards show as the board last was.

## On a server's board

- **CHECK-130** A server whose hello says `checks` among its `features` (18 SRV-222) runs its boards' checks itself, as it steps their rails (RAIL-162): everything in this spec holds there, and its errors read as on a Mac. Its host runs the Before line and the commands as `nodus-run` (18 SRV-005, the host's `exec`) in the ticket's server worktree, after its `.nodus/setup` (SRV-123), with the server's environment, one ticket at a time a project on that server.
- **CHECK-131** Agent checks and part D's runs go through the host as `nodus-run` with an account from the pool and read-only tools, as its drafts do (RAIL-193, 18 SRV-232), in the ticket's worktree (an agent check, the setup's fix) or the main checkout (the others).
- **CHECK-132** CI is read through the project's GitHub App, as the server reads pull requests (18 SRV-224, `ask_server_github`). A failed job is rerun with the App's token (`POST /repos/<owner>/<name>/actions/runs/<run>/rerun-failed-jobs`), and its log read the same way (`GET …/actions/jobs/<job>/logs`). An App that can't (it hasn't Actions' read and write permission) counts a failed job at once, with no log.
- **CHECK-133** Claude's checks a member asked for go into that member's history (SRV-183), and glow for everyone (`board-changed`). The setup's fix (CHECK-088) is nobody's step: it glows for everyone and no ⌘Z takes it back.
- **CHECK-134** An app refuses `rails:draft-checks`, `rails:change-checks` and `rails:check-again` on the board of a server that says `rails` but not `checks`, without asking it: `This server can’t run checks yet. Update the server in Settings → Servers.` Its rails show no checks button, no checks in the sentence and no `Add checks`, and its tickets are done as before.
- **CHECK-135** An app never runs a server board's checks: the server does, as it steps its rails (RAIL-053).

## What changes in spec 23

These spec 23 entries change as the parts land, each in the commit that changes the code, with a `Changed after` note as spec 23 does. Part A changed RAIL-001, TICKET-001, RAIL-006, RAIL-052, RAIL-061, RAIL-064, RAIL-080, RAIL-081, RAIL-084, RAIL-103, RAIL-104, RAIL-131, RAIL-133, RAIL-151 and TICKET-028. All of them: RAIL-001 (`checks`), TICKET-001 (`checking`, `startCommit`, `checkRun`, `passes`), RAIL-006 (the commands), RAIL-022 and RAIL-025 (header button, footer), RAIL-030 (`Add checks`), RAIL-045 (the ring), RAIL-050…RAIL-052 (a checking ticket isn't done and takes no place), RAIL-061, RAIL-081 and RAIL-084 (the prompt, retries), RAIL-064 and RAIL-065 (checking before done), RAIL-080 (CHECK-030's words), RAIL-103 and RAIL-104 (what moving and copying drop), RAIL-131 and RAIL-133 (the status, the description), RAIL-182…RAIL-186 (a draft's checks), RAIL-188 and RAIL-189 (the sentence), TICKET-020, TICKET-022 and TICKET-028 (the card, the menu, a checking ticket staying put).

## Not covered yet

- Checks kept in the repository, or shared between rails: each rail keeps its own list on the board (CHECK-001), and Claude reads the repository to fill it in.
- Running only the checks a change affects: every check runs on every ticket, unless it's reused or the ticket made no commits (CHECK-016).
- Writing a check's line by hand, removing one line, or reordering them: lines are changed through Claude's words (`Add a check…`, `Change them…`), ticked off and on, or all removed.
- The whole output of a command, or of a CI job: only the last 40 lines are kept (CHECK-015, CHECK-047).
- Commands of two tickets of one project at once, each with its own ports and database: they take turns (CHECK-014).
- Commands written for bash on Windows: they run in PowerShell, as `shellCommand` runs a line there (CHECK-013).
- Choosing which CI jobs count: every job on the commit does, and GitHub's required checks aren't read (CHECK-043). CI other than GitHub's.
- An agent check at the usage limit: its run fails, so it couldn't run (CHECK-066); it doesn't wait for the limit to reset.
- Pictures an agent check can't download with the user's GitHub token, and videos: it judges without them and is told how many it couldn't get (CHECK-064).
- Checks for a loose ticket run where it is (TICKET-036), for `Mark done` and `mark_ticket_done` (the user's word, CHECK-011), and on a `none` rail (CHECK-004).
- Sessions changing a rail's checks with tools: `create_rail` sets a new rail's commands and Before line (CHECK-036), and nothing changes an existing rail's, or sets agent checks or CI.
- A notification when a ticket's checks fail or couldn't run: the board shows it.
- `look_at_board` drawing the checks button or the bar: its picture leaves rails out.
- On a server's board, a GitHub App without Actions' write permission: failed jobs aren't rerun there (CHECK-132), and adding the permission to the App's manifest is for later.
