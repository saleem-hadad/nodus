# 26 · Selection asks

Added after 1.0.46, from feedback #22 ("select items to perform question/action/anything on the board"). You pick things on the board and ask about them in a bar right over the selection. On send, a quick Haiku call picks what the ask becomes:

- **Answer**: a bubble beside the selection, from a Claude session kept off the board, with a reply line, `Keep as note` and `Open as session`.
- **Change**: Claude changes things anywhere on the board with new board tools. What it changed glows in Claude's colour, and one ⌘Z takes back the whole ask.
- **Session**: a session card beside them, as the bottom bar starts one today.

A chip in the bar (`Answer · Change · Session`) shows the pick, and clicking another runs the ask again that way. With several sessions picked, one new session reads them all, as today. The bottom prompt bar keeps working as it does. The approved mocks are the board view "Selection asks: design".

The plan has seven parts, one pull request each:

1. Context with ids (below): Claude gets everything that was picked, each with its id.
2. The bar over the selection.
3. The answer bubble and the Haiku pick.
4. ⌘Z for everything.
5. Board change tools.
6. Change in the ask.
7. What's new slides.

Sources:
- `crates/nodus-board/src/compose.rs`: the context items, each thing's kind and id, and the template a session reads first.
- `crates/nodus-ui/src/board/bar.rs`: the selection as context (`bar_context`), what goes into a session with its reply (`context_sent_into`), the area of shapes, pictures and ink (`selected_area`).
- `crates/nodus-ui/src/board/frames.rs`: the frames picked whole (`picked_frames`).

## Part 1 · Context with ids

Before this, the bottom bar's context (BAR-025, BOARD-133) carried no ids, so a session couldn't tell which note or view the user meant and had to guess from `list_board`. Docs, frames, tickets, rails and links weren't sent at all, and shapes, pictures and ink went only as an area to look at.

### What goes

- **ASK-001** Every thing picked goes to Claude with its kind and its id. The id is the one `list_board` gives and the board tools take (`update_note`, `update_view`, `update_drawing`, `erase_from_board`, …): a session card's session id, and the note's, view's, doc's, ticket's, rail's, frame's, link's, shape's, picture's or ink stroke's own id. A ticket goes by its id, with its `T-` number beside it.
- **ASK-002** The context is, in this order: the selected Claude sessions (non-terminal cards, in board order, archived ones in the open stack included), notes with words, views, docs, loose tickets (TICKET-031), rails, the frames picked whole (ASK-010), the links between what goes (ASK-011), then the area of the shapes, pictures and ink stroke selected (ASK-012). A bubble's spot (BUBBLE-033) comes last, as before. Terminals and empty notes don't go (BAR-024). Frames and links go only along with something that counts (ASK-015): a frame holding just an empty note, with that note selected, gives no context.
- **ASK-003** The first prompt is the head `For context, I selected these on my board, each with its id (the one list_board gives and the Nodus board tools take):`, a blank line, the items with a blank line between them, then `---` between blank lines and the prompt. With only a spot, the head is `For context:`. With nothing, the prompt goes as typed.
- **ASK-004** Each item opens with a heading naming its kind, its title in curly quotes and its id: `## View “Tests” (id: 3221689e-…)`. A thing with no title, such as a frame not yet named, has none: `## Frame (id: …)`.

### Each kind

- **ASK-005** A session: `## Session “<title>” (id: <session id>)`, then BAR-025's lines: `Branch:`, its last reply quoted (or `It has no replies yet.`), and its transcript's path.
- **ASK-006** A note: `## Note (id: …)` and its words, trimmed. A view: `## View “<title>” (id: …)` and its description; a view with no description is its heading alone.
- **ASK-007** A doc: `## Doc “<title>” (id: …)`, `File: <path>` (relative to the project's folder, DOC-005), then `It starts:` and its first lines quoted. Its title is the one its card shows (DOC-011), or its file's name before the file is read. A file with no words says `It has no text yet.`; a file that couldn't be read (gone, too large or not text, DOC-049) gets the file line only.
- **ASK-008** A ticket: `## Ticket T-<number> “<title>” (id: …)`, then `On the rail “<name>”.` or `On no rail.`, and `Status: waiting`, `working`, `done` or `needs me`. Only loose tickets can be picked today (TICKET-031); the rail line is there for the tickets later parts let you pick on a rail.
- **ASK-009** A rail: `## Rail “<name>” (id: …)` and `It has <n> tickets.` (`1 ticket`, `no tickets`): those on it, as `list_board` counts them (RAIL-135).
- **ASK-010** A frame isn't selected itself (spec 17). It's **picked whole** when it holds something and everything it holds (FRAME-012: what can be framed whose centre is in it) is selected, as `Select what’s in it` (FRAME-026) or a marquee round it leaves it. It goes as `## Frame “<name>” (id: …)` and `It holds <ids>.`: the ids of what it holds, frames wholly inside it included. A loose ticket in it isn't held, so it needn't be picked.
- **ASK-011** A link goes when both its ends are on things that go (ASK-002, the area's things included): `## Link (id: …)` and `From the <kind> <id> to the <kind> <id>, labelled “<first label>”.` (no label, no `labelled`). A link with a loose end doesn't go. A link selected on its own (LINK-012) isn't context yet.
- **ASK-012** Shapes, pictures and an ink stroke still go as the area around them for `look_at_board` (BAR-042), followed by one line each, in board order with the ink last: `- Shape “<words>” (id: …)`, `- Picture (id: …)`, `- Ink mark “<words>” (id: …)`. Their words go on one line, spaces between them.

### Short and readable

- **ASK-013** Long fields are cut, with `…` after what's shown (lengths in UTF-16 units):
  - a doc's first lines: its first 5 lines with words, each at most 160, and a last `…` line when the file has more;
  - a ticket's title: 160;
  - a shape's or ink mark's words: 80;
  - a frame's ids and an area's things: the first 20, then `and <n> more` (`- and <n> more` in the area).

  A session's last reply and a note's words go whole, as before.
- **ASK-014** The template lives in `nodus-board`'s `compose.rs`. Every item says its kind and its id (`kind()`, `id()`), which later parts use to act on what was picked; an area is several things, each with its own, and a spot has none.

### The bottom bar

- **ASK-015** The bar's count (BAR-004, BAR-006's placeholder, BOARD-132) is one for each session, note, view, doc, ticket and rail that goes, and one for each thing in the area. A frame and a link come with things already counted, so they add none.
- **ASK-016** The bar still sends into a session as BAR-024 says: the one live Claude card selected, with no note with words and no view. The text then goes after what else is picked (BAR-042's area, docs, tickets, rails) with the frames and links that come with them, under ASK-003's head, the session itself left out. When nothing else is picked, the text goes as typed, even when a frame holds only that card.
- **ASK-017** Anything else starts a new session as BAR-026 and BAR-027 say (where it goes, `parents`, its name from the prompt's first line when there's context, the sticker note, the selection cleared only when there was context), and its first prompt is ASK-003's.
- **ASK-018** `/view` and `/note` don't read the selection (BOARD-136, BOARD-137), and a bubble's ask (BUBBLE-030) builds its context as the bar does, with its spot last.
- **ASK-019** Nothing else about the bar changes in part 1: its look, its tokens, its slash menu and its mic are spec 11's. The selection bar (SEL-001), the board tools and undo are later parts'.

## Part 2 · The bar over the selection

Before this, the selection bar (spec 11 SEL) sat in the prompt bar's column at the foot of the window and showed only for a card or two or more things: `N selected`, its actions and a ×. Now it's over what's picked, for one thing too, and opens with a field to ask Claude about them. The approved mocks are scenes 1 and 6 of "Selection asks: design".

Sources: `crates/nodus-ui/src/board/overlays/selection.rs` (the bar: `bar_origin`, `placeholder`, its field and keys), `crates/nodus-ui/src/board/bar.rs` (`selection_bar`, what's picked and the box round it, `ask_outcome`, `submit_ask`), `crates/nodus-ui/src/board/overlays/ink/toolbar.rs` (the ✦ on a lone shape's style bar).

### Where it shows

- **ASK-020** The bar shows over what's picked, one thing or more: cards (archived ones selected in the open stack included), notes, views, shapes, pictures, docs, rails, loose tickets and the selected ink stroke. Frames, tiles, goals and consultants don't bring it up. It isn't up while something is dragged, a marquee drawn, the board panned, a frame or rail resized, or the ring up (a press that may still be a click leaves it up); while a tool other than the Pointer is out or ink is being drawn or written; while words are being written in a note or shape; while a link is selected (its own bar, LINK-030); while the merge dialog is open; or on a read-only board (SRV-028). A lone shape with words has its style bar instead (SHAPE-070) until ASK-033.
- **ASK-021** It sits centred over the box round what's picked (the ink stroke's box included), 12px above it; when that's off the canvas or in the prompt bar's row, 12px under it; when neither fits (what's picked is taller than the room, or off the canvas), as near above it as fits. It always keeps 8px inside the canvas and clear of the prompt bar's row at its foot (96px, SHAPE-071), and follows pan and zoom.
- **ASK-022** Left to right: ✦ (Claude's sparkle, still), the field, its send button, then a divider and the selection's actions (ASK-035). The look is spec 11's § UI details › Selection bar.
- **ASK-023** The field's placeholder says what Return does with what's picked, counted as ASK-015 counts: `Reply to this session…` when one live Claude session is picked alone (BOARD-131); `Ask Claude about this <kind>…` for one thing (`note`, `view`, `doc`, `session`, `ticket`, `rail`, `shape`, `picture`, `ink mark`); `Ask Claude about these <n>…` for more; `Ask Claude to build, fix or explain…` when nothing that's picked goes to Claude (a lone terminal, an empty note).

### Keys

- **ASK-024** `/` on the board (BAR-033's guards) with something picked gives the bar's field the keyboard, with nothing typed (a lone shape's style bar turns into it, ASK-033). With nothing picked, `/` goes to the prompt bar as before.
- **ASK-025** Return in the field (no ⇧, ⌘, Ctrl or ⌥), or a click on the send button, asks (ASK-030). Nothing happens when the field is empty (trimmed) or an ask from it is still going. The field is one line. While an input method composes, its keys are its own; ⌘K still opens search.
- **ASK-026** Esc in the field lets go of the keyboard (the board has it), and a lone shape's field turns back into its style bar. The next Esc, on the board, clears the selection (BOARD-160).
- **ASK-027** While the field has the keyboard, the board's letter shortcuts are off, as in any field. When the bar goes (nothing picked any more, a drag starts, an ask clears the selection) while its field has the keyboard, the board takes it back.
- **ASK-028** What's typed stays in the field while the bar comes and goes, whatever is picked meanwhile, until it's asked.
- **ASK-029** It rises in from 6px below over 220ms (`--ease-out`) and sinks back over 130ms as it goes (MOTION-011), drawn as it last was and taking no input meanwhile.

### What an ask does

- **ASK-030** One function decides what an ask becomes from its text and what's picked (`ask_outcome`): for now, what the prompt bar's Return does with that selection. One live Claude session picked alone (BOARD-131) gets the text (ASK-032); anything else starts a new session with ASK-003's first prompt (ASK-017), its card beside the selection (ASK-031). Part 3 adds Claude's pick (Answer, Change or Session) there.
- **ASK-031** The new session's card (720×750, expanded, auto mode) goes beside the box round what's picked, 32 units away: to its right when there's room, else below it, to its left or above it, lined up with it where it can be, clear of everything on the board but frames and the archive, and out of the dock (as SESS-202 places things beside). It runs on the model and effort Settings give new sessions (MODEL-022); `parents`, its name and the prompt's sticker note are BAR-027's, and the selection clears when there was context. The board pans to show it (BOARD-133). If it can't start, the prompt is a note there (BAR-028).
- **ASK-032** Sent into the one session picked, the text goes as BAR-029 and ASK-016 say: what else is picked goes ahead of it; a session waiting on a question is opened instead.

### A lone shape

- **ASK-033** A lone shape with words keeps its style bar (SHAPE-070), with a separator and ✦ (`Ask Claude (/)`) as its last button. ✦, or `/` on the board, turns that bar into the selection bar's field in place: the style buttons go, the field comes with the keyboard, over the shape as ASK-021 places it. This field has no actions after it.
- **ASK-034** Esc in it turns it back into the style bar (ASK-026), as picking anything else does. The two bars never show at once.

### The actions, after an ask, and the prompt bar

- **ASK-035** The actions after the field are SEL-003…SEL-005's, with their tooltips and shortcuts: `New session from context` only while what's picked is all session cards with a Claude session among them, `Group` or `Ungroup`, `Frame`, `Archive`. There's no ×: Esc clears the selection (SEL-006).
- **ASK-036** Once an ask went, the field empties. The selection stays when the text went into a session (the field keeps the keyboard), and clears when a new session got context. When it couldn't go (a toast says why), what's typed stays.
- **ASK-037** The prompt bar stays as it was (spec 11 BAR): it still takes what's picked as context (BAR-024, ASK-015…ASK-017), and its `/view` and `/note` work as before; only `/` typed on the board with something picked goes to the selection bar now (ASK-024).
- **ASK-038** The send button's tooltip says what Return does: `Send to “<title>” (Return)` into a session, else `Start session (Return)`.
- **ASK-039** Nothing in this part asks Claude to pick an outcome, answers in a bubble or changes the board: those are parts 3, 5 and 6.

## Not covered yet

- Parts 3 to 7 above.
- **The pick chip** (`Answer · Change · Session`) isn't in the bar yet (part 3).
- **Tickets on a rail** can't be picked, so they don't go (ASK-008).
- **A link selected on its own** (LINK-012) isn't sent (ASK-011).
- **Frames the picked things are in** but that aren't picked whole don't go (ASK-010).
