# 25 · Consultants

Added after 1.0.44. A **consultant** is an expert on one topic, such as UX, written by one of a project's people (its **owner**). Any session in the project consults it mid-work instead of guessing or stopping for the user. Each consultant is a **brain** its owner writes, kept by Nodus in its own data folder and never in the repository. Each consultation is a fresh copy of a read-only Claude Code agent that answers from the brain, the lessons its owner accepted and the project's own docs, says where every point came from, and ends with a short block of proposed lessons and assumptions.

The plan has six parts: a spike (T-82, draft pull request "Spike: consultant agents", never merged), consultants running as plugin agents (part 1, below), the consultation in the asker's chat (part 2, below), the consultant's card on the board, the owner's review of lessons, and What's new. Parts 3 and 4 are under "Not covered yet".

Sources (new files marked so):
- `crates/nodus-views/src/consultants.rs` (new): a project's consultants read from the data folder, each one's agent file and the note sessions get. `consultants/agent.md` (new): how a copy answers and its closing block.
- `crates/nodus-views/src/skill.rs`: the project's copy of Nodus's plugin (`write_project_plugin`), beside the shared one (VIEW-159).
- `crates/nodus-sessions/src/launch.rs`: `BoardTools.consultants` (`--add-dir` and the note), `append_system_prompt`.
- `crates/nodus-core/src/nodus.rs`: `spawn_session`, `project_plugin`.
- `crates/nodus-domain/src/consult.rs` (new): a consultation's rounds, its state, the closing block read apart, an answer's points and their sources (part 2); `chat.rs`: `ChatEntry::Consult`.
- `crates/nodus-transcripts/src/consult.rs` (new): a copy's transcript followed as it grows; `chat.rs`: the consultation read from the asker's transcript.
- `crates/nodus-ui/src/chat/consult.rs` (new): the block in the chat; `view.rs`: what's open, folding and arriving.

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

## Part 2 · The consultation in the asker's chat

Added in T-84 (16's CHAT-055). The mock the user picked is the view "Consultant: mock, round 2", tab 1, "In the asker's chat". The talk with a copy shows in the chat of the session that consulted it, as one block that folds away once it's settled. Its look follows the answers the UX consultant gave the spike (T-82) for this block.

### What's read

- **CONS-030** An Agent call (`Agent`, or `Task` as older Claude Codes name it) whose `subagent_type` is `nodus:consult-<name>`, `<name>` a consultant's name by CONS-002's rule, is a **consultation**: a block, not a tool line. Every other Agent call is a tool line as before (CHAT-038), and so is a call to an agent named that way outside Nodus's plugin (`consult-ux`), and a SendMessage to anything but a consultation's copy. The block shows wherever the chat does (CHAT-029).
- **CONS-031** The consultant's name is written with each hyphen a space, each word of three letters or fewer in capitals, and the first letter a capital: `ux` is `UX`, `api-design` is `API design`, `copy` is `Copy`.
- **CONS-032** The Agent call's prompt is the first round's ask. Its result names the copy, by `toolUseResult.agentId`, else by the `agentId:` its words give. From then on, each time the chat looks at the session's transcript (CHAT-018), it reads what the copy's own transcript gained: `<session>/subagents/agent-<agent id>.jsonl` beside the session's (SESS-006). An id that isn't one (SESS-008) is never read, nor is any other file. A chat that's fed from a server (SRV-166) reads no copy's transcript, so its blocks show the asks only; a server's sessions have no consultants yet (CONS-017).
- **CONS-033** In the copy's transcript, a round starts with its first user line that isn't Claude Code's own (`isMeta`), then with each message the asker sent it later, which Claude Code hands it as from "the coordinator" (`origin.kind: "coordinator"`, as a user line or a queued command). A round's answer is its `SubagentHandback` message, which is what the asker got in auto mode, else the words of the copy's message that ended the round (its `stop_reason` anything but `tool_use`), which is what an `acceptEdits` asker gets (CONS-022). The copy's own words after its hand-back aren't the answer. The answer's closing block (CONS-014) is read apart, from its last `<consultation>` to its `</consultation>` or the end, written plainly or with `&lt;` and `&gt;`, and isn't shown as text. A copy that ran in the foreground (`-p`) answers in the Agent call's result, whose first text is the round's answer.
- **CONS-034** The block is a row of its own in Claude's column, at the Agent call. A SendMessage to the same copy (its `to`, without a ` [ref]`, is the agent id) is another round. It joins the copy's last block when that block is the chat's last row, so a call and a follow-up with nothing between them are one block. After any other row, it starts a block of its own where it was sent, holding that round and any that follow straight on. Rows stay in transcript order: an answer that comes in later fills in the round that asked for it, as a late result does its tool line (CHAT-008). A SendMessage that failed never reached the copy, so its round has no place in the copy's transcript.
- **CONS-035** The copy's hand-back to the asker (an `isMeta` line from a peer, `<agent-message from="<agent id>">`) is never shown (CHAT-005), and neither is a copy's task notification, as a user line or a queued command: it isn't a notice (CHAT-013). It ends the round whose call its `<tool-use-id>` names, and a round it ends with no answer stopped. Another task's notification is a notice as before.
- **CONS-036** A block is **consulting** while its last round has no answer and the copy hasn't stopped. It's **settled** once that round's answer's closing block says `settled: yes`, and **not settled** once it has an answer that says `settled: no` or has no closing block. It **stopped** when the copy stopped without answering (CONS-035), or when the session isn't running, as no copy works on without it. It **failed** when the call's result was an error, with its first line.
- **CONS-037** Its **assumptions** are the different `assumption:` lines of its rounds' closing blocks: each block counts its own rounds. The `lesson:` lines aren't shown; they're for the owner's review (part 4).

### How it looks

- **CONS-038** The block sits on a tool run's card (the sunken surface, a hairline, corners of 12px, no shadow; CHAT-038). Its line is 26px, like a tool's:
  - Consulting: the 12px dots (MOTION-039) in the glyph's place, then `Consulting UX` in the secondary colour at medium weight, with a light passing through it (CHAT-038).
  - Settled or not: a 7px dot in the board's done blue, `Consulted UX`, then `· settled` or `· not settled` in the tertiary colour, then `· 1 assumption` (`· 3 assumptions`) in orange (CHAT-047's), left out when there are none. Not settled stays neutral: the card's own dot calls when the asker needs the user.
  - Stopped: the red cross, `Stopped consulting UX`. Failed: the red cross, `Couldn’t consult UX`, then `· <the error's first line>` in the tertiary colour, cut to the line.
  - A chevron in the tertiary colour ends the line: right while it's folded, down while it's open.
- **CONS-039** Open, the talk sits under the line, beside a 2px rule in the strong border colour under the line's glyph. Each message is under its speaker's name (11px, medium, tertiary): `Claude` for the asker, the consultant's name for the copy. The asker's words are Markdown in the secondary colour, the copy's in the text colour, both 13px on 20px lines and selectable, with 8px between messages. A round that's still unanswered when a later one was asked, or whose copy stopped, says `No answer` in the tertiary colour. Every round shows in full.
- **CONS-040** An answer shows point by point: a blank line ends a paragraph, each list item is a point (a level deeper for each two spaces before its marker, indented 16px a level, its marker `•` or its number in the tertiary colour), a heading is its words in bold, and a fenced block, a table or a quote is one point as written. Rules are left out. Each point's **source** shows under it, 11px in the tertiary colour, its brackets dropped: the bracket that ends the point (a full stop after it stays in the point) when one of its words names a source: `brain`, `brain.md`, `lessons`, `lessons.md`, `mock`, `ticket`, `spec`, a file (a name with an extension of two to five letters, `15-motion.md`), a spec's id (`MOTION-036`) or a ticket's (`T-41`). Other brackets, and sources inside a point, stay where they are.
- **CONS-041** A point that starts `Assumption:` (or `**Assumption:**`, any emphasis) shows the word `Assumption` in orange at medium weight, then the rest in the colour of its place. Only the word is orange.

### Open, folded and moving

- **CONS-042** A block is open while its copy is consulting and folded otherwise, including every block the chat opened with. A click on its line opens or folds it at once, and what the user chose holds while the chat is up: a block they opened doesn't fold under them, and one they folded doesn't open again. A round that joins a folded block opens it while the copy works, unless the user opened or folded it.
- **CONS-043** When a block's copy stops consulting while the chat is up, the talk fades over 180ms while the block folds down to its line over 320ms (`--ease-out`), as the working line folds away (MOTION-040), and the done dot fades in over 300ms; a stop's or failure's cross springs in as a tool's does (MOTION-042). Under reduced motion and in parity shots it's folded at once.
- **CONS-044** The block arrives as a tool run does (CHAT-040). A round's ask or answer that comes in while the chat is up fades up 4px over 280ms, whole, not word by word.
- **CONS-045** While a block of Claude's turn is consulting, the working line says `Consulting UX` (MOTION-040), its dots on the one clock with the block's (MOTION-039).

## Not covered yet

- **The consultant's card** on the board (part 3), where its owner makes and edits it instead of writing the data folder by hand.
- **The owner's review** (part 4): the closing blocks' lessons and assumptions, accepted into `lessons.md` or turned down. Expect about four assumptions a round, and copies that disagree with each other.
- **What's new** slides for the release that ships consultants.
- **Consultants on a server** (spec 18). A server's data folder is 0700 under `nodus` (SRV-003), and its sessions run as `nodus-run`, which reads nothing of `nodus`'s (SRV-005). So neither the project's plugin nor the brains could be read there. They'd need a folder `nodus-run` can read but not change, as uploads have (`2750 nodus:nodus-run`), written by `serve`. Until then a server's sessions get no consultants (CONS-017). By those modes the shared plugin's folder (VIEW-159) is in the same place, and this part doesn't change that.
- **A brief `done` after an answer.** Claude Code also queues a `<task-notification>` for each background copy once it stops. When the asker's turn that reads the answer ends before that notification is taken in, the card reads `done` for a moment, and the notification then starts one more turn. That's harmless when the asker finished its ticket in that turn. It costs a rail ticket its try only when an asker ends a turn meaning to go on. The same moment of `done` comes before the answer in an `acceptEdits` card, whose answer is the notification (CONS-022). The spike's fix, holding the main thread at its Stop while its transcript has async Agent calls with no notification yet, is left out for now. A copy the user stops, or a session resumed in a new process, never brings its notification, so the card would stay `working` (as in T-21). It needs a guard first, such as counting only copies started in the session's current process and a way out.
- **Backing the rules with permissions.** Copies are told to read nothing outside the project, but nothing stops them. And `--add-dir` lets the asking session itself change the brain in `acceptEdits`. A `Read(<folder>/**)` allow rule in place of `--add-dir`, or deny rules for Edit there and for `~/.claude/projects`, could close both. They're untested, and so are their paths on Windows.
- **A smaller read of finished tickets** than `list_rails`, whose answer was 59 KB in the spike and which copies grepped as a file.
- **A rail that requires a consultation** before a ticket finishes.
