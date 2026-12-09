# The factory

Nodus is growing into a production line for software. An idea goes in at one end, and working, reviewed, shipped software comes out at the other, with Claude doing most of the work and people making the calls. It's built one part at a time, and each part has to be useful on its own before the next one starts.

This page is the map: the loop the parts serve, what each part is, and the order they're built in. Each part gets a behavior spec in [`specs/`](specs/) when it's built; [rails](specs/23-rails.md) are the first, and [checks](specs/28-checks.md) the second.

## The loop

```mermaid
flowchart LR
  intent["Intent"] --> spec["Spec"] --> plan["Plan"] --> build["Build"] --> show["Show"] --> decide["Decide"]
  decide --> learn["Learn"]
  learn -. what changes next time .-> intent
```

| Stage | The question it answers | Who decides | Where it lives in Nodus |
| --- | --- | --- | --- |
| Intent | What problem are we solving, and why? | Product | Doc cards (`intent.md`) |
| Spec | What should the next slice do? | Product, design and engineering, together | Spec session, doc cards (`spec.md`) |
| Plan | How will we build it, and check it? | Engineering | Doc cards (`plan.md`), which put tickets on a rail |
| Build | Does it work? | Engineering, with Claude | Rails, checks |
| Show | Is this right? | Everyone, in front of something running | Show bay |
| Decide | Promote, iterate or kill? | One named owner | Decide |
| Learn | What changes next time? | Whoever owns the document | Learn |

Alongside the loop, the repository's `CLAUDE.md` holds the standing rules for any Claude working in it: the real build, lint and test commands, the boundaries, what a finished piece of work reports. It's written once and kept up to date like code.

## How it should feel

- **People decide, Claude drafts.** There are no sign-off gates. The board shows what's waiting on whom, and the people who own a decision make it.
- **Small slices.** The loop runs per slice, a few days of work, not per project. Something running is shown every day or two.
- **As much process as the work needs.** A typo needs nothing written down. A schema change needs a written reason and a real debate.
- **Throwaway until promoted.** A spike stays marked as one until someone promotes it on purpose, and promoting it brings the full bar.
- **Done means checked.** Claude saying it's done isn't enough; Nodus runs the rail's checks itself, and they have to pass.
- **Everything on the board.** Each part is a thing on the board, made from what's already there (session cards, notes, arrows, views), not a screen of its own.

## The parts

| # | Part | Stage | Status | Spec |
| --- | --- | --- | --- | --- |
| 1 | Rails | Build | Shipped in 1.0.38 | [23](specs/23-rails.md) |
| 2 | Checks | Build | Specified; being built (T-207…T-211) | [28](specs/28-checks.md) |
| 3 | Doc cards | Intent, spec, plan | Next | |
| 4 | Show bay | Show | Next | |
| 5 | Spec session | Spec | Later | |
| 6 | Decide | Decide | Later | |
| 7 | Learn | Learn | Later | |
| 8 | Routes | The whole loop | Later | |
| 9 | Factory floor | The whole loop | Later | |

### 1. Rails

A rail is a work queue that runs tickets. A **ticket** is the work: a title, a brief, the checks that say it's done, and the tickets it waits for. A **session** is the worker: each ticket gets a fresh Claude session in a worktree of its own, which ends with a pull request and a short report written back on the ticket.

Inside a rail, tickets are drawn as a dependency diagram. A ticket runs once everything it needs is done, as many at a time as the rail's pace allows, and its branch starts from the branch of the ticket it needed, so pull requests stack. Rails are joined with ordinary board arrows: with one arrow to another rail a finished ticket moves on, with several it's copied to each; an arrow to a session sends it the result, and one to a sticky note adds a line. A rail is simple (rules only, no tokens between tickets) or has a brain that plans its tickets so they don't collide. Rails pause at the usage limit and go on when it resets. Claude puts work on a rail with `add_tickets`, makes one ticket, on a rail or loose on the board, with `create_ticket`, and marks one done with `mark_ticket_done`.

The full behavior is in [spec 23](specs/23-rails.md).

### 2. Checks

Before a ticket on a rail counts as done, Nodus runs the rail's own checks itself, instead of taking Claude's word, and waits for CI on the ticket's pull request. A check is a command run in the ticket's worktree, or an agent check: a sentence, such as "The PR shows the change in light and dark", that a small Claude run judges. A check that fails sends the ticket back for its second try with the failing output. A check that couldn't run isn't the session's fault: Claude fixes the rail's setup and Nodus runs it again, with no try spent.

- **On the board:** `4 checks ⌄` in a rail's header opens its list, and its sentence says `It’s done once cargo fmt, clippy and test pass in its worktree and CI is green.` A ticket being checked has a hollow, breathing ring and a thin bar with a segment per check. Its card lists each check with its result and time, a failed command's last lines, an agent check's reason, and CI's jobs.
- **Builds on:** a ticket's `finish_ticket` report, a rail's one-line draft, and the pull requests the card drawer already finds.

What was decided:

- **Where the checks come from.** Each rail keeps its own list on the board, never in the repository. Claude fills it in from `CLAUDE.md`, `AGENTS.md`, the CI workflows and the package scripts.
- **Which rails have them.** None until they get them. A rail's one-line draft adds checks to rails whose tickets change code, and none to rails that review, triage, release or write notes. `Add checks` in any rail's menu has Claude pick them, applied at once; one ⌘Z takes them back. `Add a check…` and `Change them…` take words, and each line can be ticked off.
- **Slow CI.** The ticket is `checking`, with no session running and no place taken in the rail's pace. Nodus waits up to 60 minutes for CI on the pull request's head commit and reruns a failed job once, for flakes. A commit that passed on one rail isn't checked again on the next.
- **Checks that need services.** A rail has a `Before the checks` line for setup, and a command can be marked `CI only`. When a check couldn't run, Claude rewrites the Before line and Nodus tries again.
- **Agent checks.** They read the changes, the files and the pull request, and only read. They run on Haiku, or on Sonnet when marked careful, after the commands pass and while CI runs.
- **Fewer failed tries.** The ticket's prompt lists the rail's checks so its session runs them first. A ticket's own `Done when` lines stay Claude's word.

The full behavior is in [spec 28](specs/28-checks.md).

### 3. Doc cards

`intent.md`, `spec.md`, `plan.md` and `CLAUDE.md` as cards on the board, read from the repository and kept in step with it. A plan's delivery slices go onto a rail in one click, as tickets with what each waits for, once Nodus has checked that every file path the plan names exists.

- **On the board:** four paper cards. The plan's card says how many slices it has, which paths it found and which it didn't, and offers `Put 4 slices on Code`.
- **Builds on:** views, and `add_tickets`.
- **Open questions:** where an initiative's documents live (a folder each?); how a card notices edits; editing in place or in a session.

### 4. Show bay

Each finished slice's running preview, on a board shared with product and design. They pin notes on it, and a note everyone agrees with becomes a change in `spec.md`, or a ticket.

- **On the board:** a preview tile per slice (a dev server's address, or a page), pins on it, and notes with `Agree → spec.md`.
- **Builds on:** the card drawer's servers, hosted Nodus, pages.
- **Open questions:** previews that don't run on one person's laptop; feature flags; signing in to a preview.

### 5. Spec session

A session card for product, design and one engineer, with Claude drafting and asking about the gaps that matter: failures, empty and partial states, what happens twice. It keeps what's agreed apart from what's only proposed, lists open questions with an owner and what each blocks, and writes `spec.md` as people decide.

- **On the board:** the session card with who's in it and the conversation, beside three columns: Agreed, Proposed and Open.
- **Builds on:** ask forms, the coordinator, hosted boards for several people at once.
- **Open questions:** several people in one session; how an agreement is recorded.

### 6. Decide

Promote, iterate or kill, decided by one named owner with what was shown and measured on the card. Promoting puts the full bar onto a rail as tickets: tests, review, observability, a runbook and a rollback. Killing archives the work and its branches.

- **On the board:** a decision card with the results so far and three buttons.
- **Builds on:** ask forms, rails.
- **Open questions:** who the owner is on a shared board; where the outcome numbers come from.

### 7. Learn

Write-backs, each one line to accept or skip: agreed behavior changes into `spec.md`, a mistake Claude keeps making into `CLAUDE.md`, the outcome after release into `intent.md`.

- **On the board:** a short list of proposed lines, each saying where it came from ("Review fixed the same thing in 3 pull requests").
- **Builds on:** a rail's brain, which sees the same fix come back; memory.
- **Open questions:** how many repeats make a pattern; reviewing a `CLAUDE.md` change as code.

### 8. Routes

How much process a piece of work gets. From the first sentence, Claude suggests a route, and the work only visits those stops:

| Route | For | Stops |
| --- | --- | --- |
| Ship it | A bug fix, a copy or config change | Build |
| Spike | "Would this work?" | Build, show, decide, with a timebox, marked throwaway |
| Slice | New behavior in an existing screen | Spec, plan, build, show, decide |
| Initiative | A new capability | Every stop |
| One-way door | A schema, a public contract, a vendor, money or personal data | Every stop, with a written reason and a debate first |

- **On the board:** the route as a chip on the new work, with the stops it skips faded. Anyone can change it.
- **Builds on:** rails and their arrows.
- **Open questions:** who can change a route; how a spike is promoted.

### 9. Factory floor

Whether it's working: lead time per slice, rework, how often work waits for a person, and where it piles up, across every rail on the board.

- **On the board:** a view with a few numbers and a bar per rail.
- **Builds on:** views, and the history tickets keep.
- **Open questions:** what counts as rework; comparing one week with another.

## The order

Checks, doc cards and the show bay come next. Checks make a rail's "done" mean something, doc cards feed rails from a plan, and the show bay puts running software in front of people every day or two. Decide and learn are small once those exist. Routes and the factory floor come once several rails carry real work.

## One slice through the line

Say the work is team billing.

1. **Intent.** A product manager writes `intent.md`: the problem, the outcome, what's out of scope. Claude suggests the route *initiative*.
2. **Spec.** A spec session agrees the first slice, "admins see their team's invoices", with its failure and empty states, and writes `spec.md`. One open question goes to design.
3. **Plan.** Claude explores the code and writes `plan.md` with four delivery slices. The plan's card checks its paths, and `Put 4 slices on Code` makes four tickets, the second waiting for the first.
4. **Build.** The Code rail runs them, two at a time, each in its own worktree. Checks run the tests; one fails, and its second try passes. Finished tickets move on to a Review rail whose brain reviews the pull requests in the order they build on each other.
5. **Show.** Each slice's preview goes up in the show bay. Design pins a note, everyone agrees, and it becomes a line in `spec.md`.
6. **Decide.** The owner promotes it, and the full bar lands on a Harden rail as five tickets.
7. **Learn.** Review fixed rounding in three pull requests, so Learn proposes a line for `CLAUDE.md`. A week after release, the outcome goes into `intent.md`.
