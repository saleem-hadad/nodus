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

## Not covered yet

- Parts 2 to 7 above.
- **Tickets on a rail** can't be picked, so they don't go (ASK-008).
- **A link selected on its own** (LINK-012) isn't sent (ASK-011).
- **Frames the picked things are in** but that aren't picked whole don't go (ASK-010).
