# 31 · Buttons on the board

Added after 1.0.67. Until then a project's buttons (spec 05's actions) lived in a rail that slid in from the window's right edge once the pointer reached it. Only a scheduled one (spec 20) had anything on the board, its tile. Now **every button is a pill on its board**: its icon and its name, put anywhere as a note is, made on the spot from one line and pressed where it is. Its run comes out beside it on a dotted line and goes when it's done, leaving Claude's last words under the pill. A scheduled button is the same pill with a clock ring. The edge rail is gone, and so are global buttons: a button belongs to one board, and its menu copies it to another project.

Picked on 2026-12-15 from live mockups: a pill, anywhere, made on the spot, its run beside it, one board each. Today's global buttons are dropped, not copied.

Sources:
- `crates/nodus-domain/src/action.rs` (`ProjectAction`, `ActionLists`), `board.rs` (`BoardTile`, `TileRun`, a pill's size)
- `crates/nodus-store/src/state.rs` (the top-level `actions` no longer read; `tiles`)
- `crates/nodus-actions/src/normalize.rs`, `lists.rs`, `draft.rs`, `dialog.rs`; `rail.rs` goes
- `crates/nodus-board/src/tiles.rs` (a place for every button, copying one), `create.rs`, `runs.rs`, `cards.rs` (`on_board`), `drawing.rs` (undo)
- `crates/nodus-core/src/actions.rs` (`copy`), `sessions.rs`, `schedules.rs`, `board.rs`
- `crates/nodus-wire/src/call.rs` (`actions:copy`; `actions:global` goes), `crates/nodus-server/src/dispatch.rs`
- `crates/nodus-tools/src/schema.rs`, `server.rs`, `handlers.rs` (`create_button`), `drawing.rs` (`list_board`)
- `crates/nodus-ui-board/src/board/cards/tile.rs` (the pill), `board/tiles.rs` (its menu, pressing, moving, copying), `board/button_field.rs` (the field that makes one), `board/scene.rs`, `render.rs`, `edges.rs`, `input.rs`, `menus.rs`, `frames.rs`, `history.rs`, `overlays/ring.rs`, `mod.rs` (the New grid)
- `crates/nodus-ui-base/src/actions/dialog.rs`, `dialog_view.rs` (the button dialog, opened by the board now); `icons.rs` stays, since git and voice draw its icons. The rail in `actions/mod.rs` goes, and `shell/root.rs` no longer mounts it.
- `crates/nodus-mobile/src/board.rs`, `crates/nodus-usage/src/values.rs`

## What this replaces

- The rail (05 ACT-046…ACT-066, ACT-082): the reveal strip, the slide in and out, the hint, the fan, the edge sliver. All of it goes.
- Global buttons (05 ACT-002's top-level `actions`, ACT-010, ACT-013, ACT-014's moving between lists, ACT-022's global sentence, ACT-058, ACT-062's global message, ACT-071; 20 SCHED-007; RAIL-145's hint).
- Hidden runs (05 ACT-032): every button's run is drawn, as a scheduled one's is (20 SCHED-026).
- Tiles (20 SCHED-030, SCHED-031, SCHED-033…SCHED-035): a scheduled button is a pill (BTN-011). What a tile keeps (SCHED-023's last run, SCHED-024's map, SCHED-036, SCHED-037) now holds for every button.
- The automation mode of the action dialog (20 SCHED-045…SCHED-048): there's one way to make a button (BTN-030), and words that say when make it a scheduled one.

Each change marks the old entries `Changed after 1.0.67: see BTN-…` in the same commit, as the specs' README asks.

## Data

- **BTN-001** Every action of a project has a place on that project's board: an entry in the board's `tiles` (SCHED-024's map, keyed by the action's id; the key stays `tiles`). Each entry holds `x` and `y` (rounded) and, as before, `last`, its last run (SCHED-023). `handled` is kept only for a scheduled action. Saving an action and opening the board bring the map in line: an action with no entry gets one (BTN-004), and an entry whose action is gone is dropped. Removing a schedule keeps the entry, now without `handled`.
- **BTN-002** Global actions are gone. `state.json`'s top-level `actions` is no longer read, and the next save leaves it out. An action's `global` is dropped when it's read and never written. `actions:global` goes; `actions:save` and `actions:remove` return `{ project }`. The drafter never gets ACT-022's global sentence. Starting a run looks only in the project's own list; when the action isn't there it throws `That button no longer exists`.
- **BTN-003** The app calls them **buttons** everywhere: `Edit button`, `Delete “<name>”?`, `Couldn't run <name>: …`, `That button no longer exists`. It no longer says *action* or *automation* to the user. Code and `state.json` keep their names (`ProjectAction`, `actions`, `tiles`, `actions:*`).
- **BTN-004** A button with no place yet gets one:
  - Made on the spot (BTN-031): where its field was, the field's top-left, or the nearest free spot to it.
  - Made any other way (`create_button` with no `at`, `Copy to`, a board opened for the first time with buttons that have no place): beside the note pad. That's the first free spot in a column whose top is the dock's top, 32 units right of the dock, stepping 44 units down. A spot is free when it's clear of the board's cards, notes, views, shapes, frames, rails and other buttons, with a 16-unit margin.
  - The buttons a project had before this version line up that way the first time its board opens, in their old rail order.
- **BTN-005** `actions:copy(projectId, actionId, toProjectId)` copies a button to another project with a new id and `createdAt` now. The name, icon, description, prompt and schedule are copied as they are, and the schedule is handled from now (SCHED-024). The copy gets its place on that project's board as BTN-004 says. Returns the copy. Errors: `Unknown project <id>`, `That button no longer exists`.
- **BTN-006** The core places things around a pill without measuring text. A pill's size is reckoned from its name: 7.5 units a character plus its fixed parts (BTN-010), between 96 and 240 wide and 32 tall. With a last-run line (BTN-013) it's 52 tall and at least as wide as the line, up to 280. `BoardTile::rect` gives this size, so notes, views, runs and new buttons keep clear of a pill as they did of a tile. The board draws the pill at its text's real width.
- **BTN-007** A copy of Nodus from before this change drops the places of unscheduled buttons when it opens a board (SCHED-024). Opening the board here again puts them back beside the note pad (BTN-004).

## The pill

- **BTN-010** A button is a pill on the board, 32 units tall:
  - Radius 16, on `bg_elevated`, with a 1-unit `border_strong` hairline and the small card shadow.
  - 10 units of padding on the left and 12 on the right, then its icon: 16 units, in the accent, the lucide icon its `icon` names (`zap` for an unknown one, ACT-081).
  - 6 units on, its name: 13, medium weight, primary.
  - Its width follows the name, up to 240 units, and a longer name is cut with `…`.
- **BTN-011** A scheduled button has its clock ring in place of its icon, 16 units. The ring fills toward the next run, is full while a run goes, and is empty while paused (SCHED-032). After the name comes when it next runs, in 11-unit tertiary tabular figures: `in 2h 14m` within six hours, `17:00` later today, `tomorrow 9:00`, `Tue 9:00`, or `Paused`. The board redraws every 20 seconds while it has a scheduled button.
- **BTN-012** While a run of the button is on the board, the board's status dot follows the name: working, or waiting when the run needs the user.
- **BTN-013** Under the pill, 4 units down and level with its name, is its last run on one line, 11 units:
  - An accent dot when it's unread.
  - Claude's last words: primary text while unread, secondary once read. The line is cut with `…` at 280 units, and says `Finished` when there are no words.
  - ` · ` and when, in tertiary: `9:02`, `yesterday 9:02`, `Tue 9:02`, with ` · ran late` for a late scheduled run (SCHED-021).
  - A run that couldn't start says `Couldn’t start: <why>` (SCHED-022) in the red.
  - There's no line before the first run, or while a run is on the board.
- **BTN-014** A selected or dragged pill has the accent ring (2 units, outside its edge), as other things do. The pointer over a pill is a hand.

## Pressing it

- **BTN-020** Pressing a pill selects it (BOARD-186). Letting go without moving past the drag tolerance presses the button:
  - With no run of it on the board, it runs (ACT-031), with the run beside it (BTN-021).
  - With a run on the board, it shows that run's card.
  - ⇧-click adds the pill to the selection, or takes it out, and never runs it. A marquee selects pills as it does notes.
  - A double-click is two presses. The tile's double-click that opened the last run goes; the last-run line does that (BTN-023).
- **BTN-021** The run's card comes out beside its pill (SCHED-026, now for every button), placed as `run_spot` places a tile's run: beside the pill, clear of the board's things. It's drawn while it runs. SCHED-037's dotted line and light run between the pill and the card. Taking the run over makes it an ordinary card (ACT-043) that stays where it is, and the line goes.
- **BTN-022** When the run's turn ends it leaves the board as runs do (ACT-037). Its light runs back along the line, and its last words land under the pill, unread (SCHED-023, now for every button). ACT-039's toast still shows, but only while the pill is out of view.
- **BTN-023** Clicking the last-run line opens that run (SCHED-036): its card while it's on the board, otherwise its transcript in the read-only preview. The run is then read (`board:see-tile`).

## Moving and changing it

- **BTN-025** A pill is dragged as a note is and saved where it lands (`board:move-tile`, rounded). Selected things move together. Dropped on the archive or the note pad, it goes back to where it was. A frame holds a pill that lies in it and groups glue it in (spec 17), as they do notes. Links don't hold it.
- **BTN-026** ⌘Z undoes a pill's move, a new button and a delete (BOARD-191). Undoing a delete brings the button back with its prompt, schedule, place and last run. Making and deleting a button change the project's actions, not only the board, so they're undo steps of their own: today's snapshot diff covers a tile's moves only.
- **BTN-027** The pill's menu has these items, in order:
  1. `Run`, or `Show run` while its run is on the board.
  2. `Open last run`, when it has one.
  3. A separator.
  4. `Edit…` (BTN-040).
  5. For a scheduled button: `Pause schedule` or `Resume schedule`, then `Remove schedule` in the red. Removing the schedule keeps the button.
  6. `Copy to`, opening a submenu of the other projects (BTN-045).
  7. A separator.
  8. `Delete…` in the red. It asks `Delete “<name>”?` with `The button and its prompt are deleted. A run already going keeps going.` and a red `Delete`.

  ⌫ (Delete off a Mac) with pills selected deletes them without asking, as it does notes, and ⌘Z brings them back.

## Making one

- **BTN-030** There are three ways in, and each opens the field (BTN-031). None of them works over the dock.
  - The board's menu has `New button here…` (`Zap`) after `New note here`. It takes the place of `New automation here…` (SCHED-048).
  - The long-press ring has a `Button` wedge after `Note`.
  - The New grid's `Automation…` tile becomes `Button` (`Zap`, `Runs a prompt when you press it`), last in its second row (09 BOARD-147). It opens the field in the middle of the view. Changed after 1.0.67: the tile was `Button…`, after `View…` in the Watch group.
- **BTN-031** The field is a one-line field on the spot, shaped like a pill: 32 units tall, 240 wide and growing with what's typed up to 420, with an accent outline. It takes the keyboard, and its placeholder is `What should it do?`. Esc closes it. A press elsewhere closes it while it's empty, and leaves it open once something is typed.
- **BTN-032** Enter with words in the field drafts the button with `actions:draft` (ACT-019…ACT-027):
  - While it drafts, the field shows Claude's look in its place (spec 15): the sparkle and `Writing the button…`.
  - When the draft comes back, the pill takes the field's place with spec 15's arrival. It's saved as a new button with the draft's name, icon and prompt, and the typed words as its description.
  - If the draft's `when` reads as a schedule (SCHED-008), the button is saved with it. So `every weekday at 9, sum up the open PRs` makes a scheduled button.
  - If the draft fails, the field comes back with the words and `Claude couldn’t draft it: <message>` under it in the red. Enter tries again.
- **BTN-033** The new button is selected. ⌘Z takes it away again.
- **BTN-034** There's one field open at a time. A draft goes on after its field turns into Claude's look, so a second button can be started while the first is drafting, each in its own place.

## The button dialog

- **BTN-040** `Edit…` opens the action dialog, now the button dialog (`Edit button`), on its review step. `Redraft…` still goes back to the describe step. Nothing else opens it, since buttons are made on the board (BTN-030).
  - There's no `Use in every project` (ACT-071).
  - The When row keeps `When I press it` | `On a schedule` (SCHED-040).
  - SCHED-045's automation titles, texts, examples and `Add automation` go.

## Copying

- **BTN-045** `Copy to` lists the other projects by name, in the projects grid's order: on a board in the app, the projects on this Mac; on a server's board, the other projects on that server. Archived projects aren't listed. With no other projects, the item is off. It's a submenu: its rows show beside it while the pointer rests on it. Picking one copies the button (BTN-005), and the board's toast says `Copied “<name>” to <project>`.

## Sessions

- **BTN-050** Sessions get a `create_button` tool, `{ description, at? }`. `at` works as `create_ticket`'s does: `{ x, y }` in board coordinates, or a frame's id. It drafts as BTN-032 does and puts the pill at `at`, or at the nearest free spot right of the calling session's card. It returns the button's id, name, prompt and, when it has one, its schedule said back. A run of a button can't make buttons: `A button’s run can’t make buttons`.
  - It's every session's, listed after `create_ticket`, with its allow rule after `mcp__nodus__create_ticket` (`BOARD_TOOL_RULES` 42 → 43, `COMMON_TOOL_NAMES` 16 → 17). A button's run has it listed and is refused before anything else; a run the user took over is an ordinary session and can (ACT-043). Code: `nodus-tools` `handlers.rs` (`create_button`, the `ButtonMaker` the core gives it), `nodus-core` `actions.rs` (`CoreButtons`: `actions:draft` and `actions:save`).
  - What it's given is checked before Claude drafts anything: `description` a string (`description must be a string`) with words in it (`description is required: what pressing the button does, in a sentence`), and `at` as `create_ticket`'s is checked (`at must be {"x": …, "y": …} …`, `at: there’s no frame with the id “<id>” on this board; list_board lists the frames`). A draft that fails says `Claude couldn’t draft it: <message>`, and nothing is saved.
  - It's saved as the field saves one (`spot_button`): the draft's name, icon and prompt, the trimmed words as its description, and the draft's `when` as its schedule when that reads as one. Its pill is sized by its name (BTN-006) and placed on the board as it is once the draft is back: near `at`'s point, at the first free slot of `at`'s frame, which grows to hold it (FRAME-024), or beside the caller's card (`place_by_tool`, as a loose ticket goes). It answers `{id, name, prompt, schedule?, x, y, w, h, frame?}`, `schedule` said back as SCHED-006 says it.
  - Making it goes to the window as the session's change (04 TOOL-127): the button made (`Change::buttons`) and a frame that grew, so it glows as the session's and ⌘Z takes it back with the turn (BTN-026). The pill comes with the board's next snapshot. It counts `button_new` via `tool` once it's saved (BTN-070).
  - `list_board` lists the board's buttons after its rails, when there are any, in the project's order: `{id, name, x, y, w, h, schedule?, paused?: true}`, the box being the pill as the core reckons it (BTN-006).
  - `INSTRUCTIONS` name it among what the board holds, `shapes, frames (create_frame), buttons (create_button) and links`, and stay within Claude Code's 2048 (2046 units, from 2047; a test checks the length): `For a mockup, a comparison or a small tool that needs HTML` becomes `For a mockup, comparison or small tool needing HTML`, `which hands the building to the view’s own session` becomes `which hands the building to its own session`, `look_at_board shows the board as a picture` becomes `look_at_board shows it as a picture`, and `To write a spec, plan or doc` becomes `For a spec, plan or doc`.
  - Its description: `Puts a button on the user’s Nodus board: a pill that runs a prompt in a new session each time the user presses it. Its name, icon and prompt are drafted from description, and words there that say when, such as every weekday at 9, make it run on that schedule too. It goes beside your card unless at says where. Use it when the user asks for a button. Returns its id, name, prompt, place and schedule.`

## Server boards and phones

- **BTN-060** A server's board (spec 18) has buttons as a board in the app does. The server keeps them, places them and runs them, scheduled ones by its own ticker, and answers `actions:copy` for its own projects. Every member sees a press, its run and its result as they happen. A read-only member sees the pills and their last runs and can open a run, but can't press, move, edit, copy or delete a button, and gets no way to make one: a press on a pill opens its last run, and its menu has only `Open last run` (none before its first run). A board read-only because its server is away (SRV-028) is the same.
- **BTN-061** Phones (`nodus-mobile`) draw a button as they draw a tile now, titled `Button`, or `Scheduled button` for a scheduled one, where it said `Scheduled action` (MOB-203). Its runs show beside it, as they do on the Mac.

## Usage

- **BTN-070** What's counted (spec 29):
  - Pressing a pill, or `Run` in its menu, counts `session_new` via `button` or `menu` (USAGE-060, which named the rail), in `board/commands.rs` `run_action`.
  - A scheduled run still counts `automation_run` via `schedule` (USAGE-136). Its menu's `Run` is `session_new` now, so `automation_run` via `menu` is no longer sent.
  - Making a button counts a new feature, `button_new`, via `menu`, `ring`, `grid` or `tool`, once it's saved. `automation_new` (USAGE-135) is no longer sent.
  - The ring's `Button` wedge counts `ring_pick` with a new kind, `button` (USAGE-090).
  - `docs/usage.md` says the same.
