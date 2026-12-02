# 25 · Consultants

Added after 1.0.44. A **consultant** is an expert on one topic, such as UX, written by one of a project's people (its **owner**). Any session in the project consults it mid-work instead of guessing or stopping for the user. Each consultant is a **brain** its owner writes, kept by Nodus in its own data folder and never in the repository. Each consultation is a fresh copy of a read-only Claude Code agent that answers from the brain, the lessons its owner accepted and the project's own docs, says where every point came from, and ends with a short block of proposed lessons and assumptions.

The plan has six parts: a spike (T-82, draft pull request "Spike: consultant agents", never merged), consultants running as plugin agents (part 1, below), the consultation in the asker's chat, the consultant's card on the board, the owner's review of lessons, and What's new. Parts 2 to 4 are under "Not covered yet".

Sources (new files marked so):
- `crates/nodus-views/src/consultants.rs` (new): a project's consultants read from the data folder, each one's agent file and the note sessions get. `consultants/agent.md` (new): how a copy answers and its closing block.
- `crates/nodus-views/src/skill.rs`: the project's copy of Nodus's plugin (`write_project_plugin`), beside the shared one (VIEW-159).
- `crates/nodus-sessions/src/launch.rs`: `BoardTools.consultants` (`--add-dir` and the note), `append_system_prompt`.
- `crates/nodus-core/src/nodus.rs`: `spawn_session`, `project_plugin`.

## Part 1 · Consultants run as plugin agents

### Where they live

- **CONS-001** A project's consultants live in Nodus's data folder, never in the repository or `state.json`: `<userData>/consultants/<project id>/<name>/`, holding `brain.md` and `lessons.md`. On a Mac that's `~/Library/Application Support/Nodus/consultants/…`. Nodus only reads these files in this part. Their owner writes them by hand until the consultant's card can.
- **CONS-002** A consultant is a folder in its project's folder with a `brain.md` in it. Its folder's name is its name, which names its agent (CONS-012), so it's lowercase letters, digits and hyphens, starting with a letter or digit, at most 50 long: `ux`, `api-design`. Any other folder is left out, with the log line `[consultants] left out <name>: a consultant's folder is named with a-z, 0-9 and -`. A folder without `brain.md` and files beside the folders are ignored. Consultants go in order of name.
- **CONS-003** `brain.md` starts with an `Owner: <name>` line and an `Ask me about: <topics>` line, then the owner's thinking in their own words. Nodus reads only those two lines: the first line that starts with each label (spaces around it and the label's case aside), the rest of it trimmed. An empty one counts as missing. Without `Owner:` the owner is `one of this project's people`; without `Ask me about:` the topics are the consultant's name. `lessons.md` holds the lines its owner accepted, one a line (`- 2026-11-14: …`), and may not be there yet. Copies read both whole (CONS-011).

### Its agent

- **CONS-010** A project with consultants has its own copy of Nodus's plugin, `<userData>/claude-plugin/<project id>/`. It holds the shared plugin's `.claude-plugin/plugin.json` and `skills/views/SKILL.md` (VIEW-159), and `agents/consult-<name>.md` for each consultant. Claude Code names a plugin's agents after the plugin, so they read `nodus:consult-<name>` (`nodus:consult-ux`), `nodus:views` stays as it is, and only that project's sessions see its consultants. The copy is written as each of the project's sessions starts, just before Nodus asks the session host to start it, because Claude Code reads agents only when a session starts: in the spike, an agent file written after a session started was never found in it. The spike's other ways, not taken:
  - The shared plugin would show every project's consultants to every session.
  - `--agents '<json>'` puts the whole agent on the command line, where `ps` shows it, and Windows caps a command line at 32K.
  - A second plugin also named `nodus` works in Claude Code 2.1.281 only because it merges two plugins with one name.
- **CONS-011** The brain is read, not written into the agent. The agent names the absolute paths of `brain.md` and `lessons.md`, and each copy reads them before anything else (two Reads, under a second). Claude Code never reloads an agent file in a running session: in the spike, a session asked a copy for its stamp after the file was rewritten from `v1` to `v2`, and it still said `v1`. So a lesson written into the file would never reach the sessions already running, such as a rail's session that works through many tickets.
- **CONS-012** The agent file is front matter, a blank line, then the prompt (CONS-013, CONS-014):
  ```
  ---
  name: consult-<name>
  description: "<description>"
  tools: Read, Grep, Glob, ToolSearch, mcp__nodus__list_rails, mcp__nodus__list_views, mcp__nodus__get_view
  model: opus
  ---
  ```
  - `description` is a JSON string, which YAML reads back as written: `The <name> consultant for this project, written by <owner>. Ask me about: <topics>. Consult me mid-work when your task touches any of these, instead of guessing or stopping to ask the user, or when the user tells you to. I only read, and say where each answer comes from.` It's how the asking session knows when to consult it.
  - `tools` are read-only. ToolSearch is there because the board tools are deferred: in the spike, copies loaded `list_rails` with it before calling it. The three board tools are in `BOARD_TOOL_RULES`, so they're allowed outright and a copy never stops to ask. `list_views` and `get_view` are there because the spike's copies, sent to a mock they couldn't open, went looking for it in Nodus's `state.json` and in other sessions' transcripts.
  - `model: opus` is the strongest model Claude Code names. In 2.1.281 it resolves to `claude-opus-5-5[1m]`.
- **CONS-013** The prompt (`consultants/agent.md`) tells a copy that it's the consultant, a fresh copy started for one consultation, answering for its owner, and then how to answer:
  - Read `brain.md` and `lessons.md` first. They're its owner's thinking and its first source.
  - Only read: never change a file, run a command or start anything.
  - Look things up before answering, in this order: the brain and lessons; the asker's project (its CLAUDE.md, and its `docs/specs/` and `docs/factory.md` when it has them); finished tickets, through `list_rails`, grepping its answer when it comes back as a file; views and mocks through `list_views` and `get_view`.
  - The brain and lessons win over everything else except a spec that settles the exact question and a decision the user made for the asker's work. When it disagrees with one of those, it says so as an assumption and doesn't override it. (In the spike, two of three copies overrode a colour the user had picked.)
  - Read nothing else outside the project: not other sessions' transcripts, not Nodus's own files, not anyone's memory.
  - Every point says where it came from, in brackets after it: `(brain.md)`, `(lessons.md 2026-11-14)`, `(docs/specs/15-motion.md MOTION-036)`, `(T-41)`.
  - When nothing written covers a question, give the best guess anyway, marked `Assumption:` with why. Never answer only "ask the user".
  - Decision first, then why, a few lines a question. When the asker gives options, pick one.
  - The asker may come back in the same conversation (Claude Code says the message is from "the coordinator"). Answer only what's new.
- **CONS-014** Every answer ends with the **closing block**, and nothing after it:
  ```
  <consultation>
  settled: yes
  lesson: one line your owner could accept as a rule, learned from this question
  assumption: one line for each guess you made that isn't written anywhere
  </consultation>
  ```
  - `settled:` comes first and is `yes` or `no`. It's `no` only while a question is still open that only the owner can answer, and the answer names that question just before the block.
  - Any number of `lesson:` lines, one for each new rule worth keeping, and none when there's nothing new to learn.
  - Any number of `assumption:` lines, one for each guess that isn't written anywhere, and none when it made no guesses.
  - Where the answer arrives depends on the asker (CONS-022). In a card in auto mode, which is how a rail's sessions run, it's the copy's `SubagentHandback` message: `Another Claude session sent a message: <agent-message from="<agent id>">…`. In an ordinary card (`acceptEdits`), it's the `<result>` of the copy's `<task-notification>`, with its `<` and `>` written as `&lt;` and `&gt;`. Under `-p`, it's the Agent call's result.
  - The chat block (part 2) reads the block from there, and the owner's review (part 4) gets its lessons and assumptions. The spike's copies kept this shape in 7 of 7 rounds, with 2 to 9 assumptions a round. Part 1's live run kept it in 3 of 3, with 2 to 3 assumptions.
- **CONS-015** Each of the plugin's files is written only when it says something new (VIEW-159), through `<name>.<pid>.<n>.tmp` and a rename. `<n>` counts the app's writes, so two sessions starting at once never share a temporary file. Since copies read the brain, a consultant's agent changes only with its name, its `Owner:` or `Ask me about:` line, or a new Nodus. New thinking or a new lesson changes no file. A consultant that's gone (its folder removed, its `brain.md` gone or its folder renamed out of CONS-002) loses its `agents/consult-<name>.md`. Other files in `agents/` stay.
- **CONS-016** A project without consultants gets no copy: its sessions load the shared plugin as before (VIEW-159), with no `--add-dir` and no note. When its last consultant goes, its `agents/` loses its `consult-*.md` files and its sessions go back to the shared plugin. The copy's folder stays, so sessions already started from it keep their `nodus:views`.
- **CONS-017** No copy is written for a terminal (it has no Claude), or on a server (see "Not covered yet"). When the copy can't be written, Nodus logs `[consultants] couldn’t write the plugin of project <id>: <error>` and starts the session with the shared plugin, as if the project had no consultants.

### What a session gets

- **CONS-020** Every Claude process Nodus starts in a project with consultants and gives the board tools (cards, a rail's sessions, brains, action runs, a coordinator, a doc's Claude; SESS-123) gets `--add-dir <userData>/consultants/<project id>` straight after the tool rules, then `--plugin-dir <userData>/claude-plugin/<project id>` instead of the shared folder. `--add-dir` takes a list too, so an option follows it. Without it, a copy started from a card in `acceptEdits` (SESS-122) is refused its brain (`Path is outside allowed working directories`); a rail's session in auto mode was allowed. It also lets the session itself change files there in `acceptEdits`, which the copies can't (CONS-012). A host that doesn't relay the board tools gets none of this, as it gets no plugin.
- **CONS-021** It's also told about the consultants, joined to its `--append-system-prompt`:
  ```
  This project has consultants, experts on one topic each that its people wrote:
  - <name> (the nodus:consult-<name> agent): <topics>
  When your work needs a choice on a consultant's topic that your task and the project's docs don't settle, consult it with the Agent tool instead of guessing or asking the user, and whenever the user tells you to. Say what you're working on and what you need decided. Its answer comes back to you as a message: wait for it before you make that choice, and carry the talk on with SendMessage to the same agent until it's settled.
  ```
  - There's one line for each consultant, by name. In the spike, neither of two sessions consulted on their own with only the agent's description to go on, and one of one did with a line naming the consultant. No rail requires a consultation yet.
  - Claude Code 2.1.281 reads only the last `--append-system-prompt` it's given (given two, a session knew only the second). So the note joins whatever prompt the session's other arguments carry, a run's (ACT-028) or a brain's (VIEW-090), after a blank line, rather than adding a second one. The coordinator's, rail's and doc's notes (COORD-030, RAIL-122, DOC-082) are joined the same way now.
- **CONS-022** How a consultation runs is up to Claude Code. Nothing in Nodus drives it. What the spike and part 1's live run saw in 2.1.281:
  - In a card, which is interactive, every Agent call goes to the background at once (`isAsync: true`; the copy's `.meta.json` says `"requestShape":"background"`), and the asker's turn usually ends straight away. The running copy keeps the card working (an agent at work keeps its card working, 02). Under `-p` the call waits.
  - In auto mode, the copy answers with `SubagentHandback`, which wakes the asker before the copy's own SubagentStop. So the card never read `done` between a question and its answer, and a rail's ticket keeps its try (RAIL-064): 6 of 6 rounds in the spike, and 1 of 1 in part 1. A `<task-notification>` then starts one more short turn, whose result only says the report came as a message.
  - In `acceptEdits` (2 of 2 rounds in part 1), the copy just ends with its answer. The asker is woken by the `<task-notification>` about 0.1 s after the copy's last line, so the card can read `done` for that moment. That's harmless for a card, but it would cost a rail's ticket its try. A rail's sessions run in auto mode (RAIL-060), so they take the hand-back path.
  - SendMessage `{to: <agent id>}` resumes the same copy with its context, appending to its transcript.
  - Each consultation is a fresh copy, which never sees another copy's conversation.
  - A first round took 2 to 6 minutes, a follow-up about 1½. Each Opus copy cost $0.65 to $2.
- **CONS-023** Nothing goes into the repository. The brain, the lessons, the agents and the plugin are all in Nodus's data folder, and a session reaches them through `--add-dir` and `--plugin-dir`. `git status` in the project stays clean.

## Not covered yet

- **The consultation in the asker's chat** (part 2): a block built from the Agent call, the copy's `.meta.json`, the SendMessage rounds and the hand-backs, with the hand-back line and its task notification folded into it, and each round's answer taken from the hand-back, not the copy's last text.
- **The consultant's card** on the board (part 3), where its owner makes and edits it instead of writing the data folder by hand.
- **The owner's review** (part 4): the closing blocks' lessons and assumptions, accepted into `lessons.md` or turned down. Expect about four assumptions a round, and copies that disagree with each other.
- **What's new** slides for the release that ships consultants.
- **Consultants on a server** (spec 18). A server's data folder is 0700 under `nodus` (SRV-003), and its sessions run as `nodus-run`, which reads nothing of `nodus`'s (SRV-005). So neither the project's plugin nor the brains could be read there. They'd need a folder `nodus-run` can read but not change, as uploads have (`2750 nodus:nodus-run`), written by `serve`. Until then a server's sessions get no consultants (CONS-017). By those modes the shared plugin's folder (VIEW-159) is in the same place, and this part doesn't change that.
- **A brief `done` after an answer.** Claude Code also queues a `<task-notification>` for each background copy once it stops. When the asker's turn that reads the answer ends before that notification is taken in, the card reads `done` for a moment, and the notification then starts one more turn. That's harmless when the asker finished its ticket in that turn. It costs a rail ticket its try only when an asker ends a turn meaning to go on. The same moment of `done` comes before the answer in an `acceptEdits` card, whose answer is the notification (CONS-022). The spike's fix, holding the main thread at its Stop while its transcript has async Agent calls with no notification yet, is left out for now. A copy the user stops, or a session resumed in a new process, never brings its notification, so the card would stay `working` (as in T-21). It needs a guard first, such as counting only copies started in the session's current process and a way out.
- **Backing the rules with permissions.** Copies are told to read nothing outside the project, but nothing stops them. And `--add-dir` lets the asking session itself change the brain in `acceptEdits`. A `Read(<folder>/**)` allow rule in place of `--add-dir`, or deny rules for Edit there and for `~/.claude/projects`, could close both. They're untested, and so are their paths on Windows.
- **A smaller read of finished tickets** than `list_rails`, whose answer was 59 KB in the spike and which copies grepped as a file.
- **A rail that requires a consultation** before a ticket finishes.
