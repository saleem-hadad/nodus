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
- `crates/nodus-ui-board/src/board/bar.rs`: the selection as context (`bar_context`), what goes into a session with its reply (`context_sent_into`), the area of shapes, pictures and ink (`selected_area`).
- `crates/nodus-ui-board/src/board/frames.rs`: the frames picked whole (`picked_frames`).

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
- **ASK-009** A rail: `## Rail “<name>” (id: …)` and `It has <n> tickets.` (`1 ticket`, `no tickets`): those on it, as `list_board` counts them (RAIL-135). The same item goes for a rail mentioned with `@` in a session's composer or the board's prompt bar, with its job and open tickets after those lines (16 CHAT-059, 11 BAR-044); a rail selected on the board gives neither.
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

Sources: `crates/nodus-ui-board/src/board/overlays/selection.rs` (the bar: `bar_origin`, `placeholder`, its field and keys), `crates/nodus-ui-board/src/board/bar.rs` (`selection_bar`, what's picked and the box round it, `ask_outcome`, `submit_ask`), `crates/nodus-ui-board/src/board/overlays/ink/toolbar.rs` (the ✦ on a lone shape's style bar).

### Where it shows

- **ASK-020** The bar shows over what's picked, one thing or more: cards (archived ones selected in the open stack included), notes, views, shapes, pictures, docs, rails, loose tickets and the selected ink stroke. Frames, tiles, goals and consultants don't bring it up. It isn't up while something is dragged, a marquee drawn, the board panned, a frame or rail resized, or the ring up (a press that may still be a click leaves it up); while a tool other than the Pointer is out or ink is being drawn or written; while words are being written in a note or shape; while a link is selected (its own bar, LINK-030); while the merge dialog is open; or on a read-only board (SRV-028). A lone shape with words has its style bar instead (SHAPE-070) until ASK-033.
- **ASK-021** It sits centred over the box round what's picked (the ink stroke's box included), 12px above it; when that's off the canvas or in the prompt bar's row, 12px under it; when neither fits (what's picked is taller than the room, or off the canvas), as near above it as fits. It always keeps 8px inside the canvas and clear of the prompt bar's row at its foot (96px, SHAPE-071), and follows pan and zoom.
- **ASK-022** Left to right: ✦ (Claude's sparkle, still but while Claude picks), the field, the chip once an ask went to Claude's pick (ASK-043), its send button, then a divider and the selection's actions (ASK-035). The look is spec 11's § UI details › Selection bar.
- **ASK-023** The field's placeholder says what Return does with what's picked, counted as ASK-015 counts: `Reply to this session…` when one live Claude session is picked alone (BOARD-131); `Ask Claude about this <kind>…` for one thing (`note`, `view`, `doc`, `session`, `ticket`, `rail`, `shape`, `picture`, `ink mark`); `Ask Claude about these <n>…` for more; `Ask Claude to build, fix or explain…` when nothing that's picked goes to Claude (a lone terminal, an empty note).

### Keys

- **ASK-024** `/` on the board (BAR-033's guards) with something picked gives the bar's field the keyboard, with nothing typed (a lone shape's style bar turns into it, ASK-033). With nothing picked, `/` goes to the prompt bar as before.
- **ASK-025** Return in the field (no ⇧, ⌘, Ctrl or ⌥), or a click on the send button, asks (ASK-030). Nothing happens when the field is empty (trimmed) or an ask from it is still going. The field is one line. While an input method composes, its keys are its own; ⌘K still opens search.
- **ASK-026** Esc in the field lets go of the keyboard (the board has it), and a lone shape's field turns back into its style bar. The next Esc, on the board, clears the selection (BOARD-160).
- **ASK-027** While the field has the keyboard, the board's letter shortcuts are off, as in any field. When the bar goes (nothing picked any more, a drag starts, an ask clears the selection) while its field has the keyboard, the board takes it back.
- **ASK-028** What's typed stays in the field while the bar comes and goes, whatever is picked meanwhile, until it's asked.
- **ASK-029** It rises in from 6px below over 220ms (`--ease-out`) and sinks back over 130ms as it goes (MOTION-011), drawn as it last was and taking no input meanwhile.

### What an ask does

- **ASK-030** One function decides what an ask becomes from its text and what's picked (`ask_outcome`). One live Claude session picked alone (BOARD-131) gets the text (ASK-032); anything else goes to Claude's pick (ASK-040), which makes it an answer in a bubble (ASK-050), a change to the board (ASK-082, added in part 6) or a new session with ASK-003's first prompt (ASK-017), its card beside the selection (ASK-031). On a server board it goes straight to that session (ASK-069).
- **ASK-031** The new session's card (720×750, expanded, auto mode) goes beside the box round what's picked, 32 units away: to its right when there's room, else below it, to its left or above it, lined up with it where it can be, clear of everything on the board but frames and the archive, and out of the dock (as SESS-202 places things beside). It runs on the model Claude's pick gave (ASK-042), else on the model and effort Settings give new sessions (MODEL-022); `parents`, its name and the prompt's sticker note are BAR-027's. The selection stays for the chip (ASK-044); on a server board, where there's no chip, it clears when there was context. The board pans to show it (BOARD-133). If it can't start, the prompt is a note there (BAR-028).
- **ASK-032** Sent into the one session picked, the text goes as BAR-029 and ASK-016 say: what else is picked goes ahead of it; a session waiting on a question is opened instead.

### A lone shape

- **ASK-033** A lone shape with words keeps its style bar (SHAPE-070), with a separator and ✦ (`Ask Claude (/)`) as its last button. ✦, or `/` on the board, turns that bar into the selection bar's field in place: the style buttons go, the field comes with the keyboard, over the shape as ASK-021 places it. This field has no actions after it.
- **ASK-034** Esc in it turns it back into the style bar (ASK-026), as picking anything else does. The two bars never show at once. Nor does the selection bar show with a rail's add bar (23 TICKET-010), the other bar it never shows with: while the add bar is open, a selected rail's selection bar is hidden, and it's back once the add bar closes. Changed after 1.0.54: there was no add bar.

### The actions, after an ask, and the prompt bar

- **ASK-035** The actions after the field are SEL-003…SEL-005's, with their tooltips and shortcuts: `New session from context` only while what's picked is all session cards with a Claude session among them, `Group` or `Ungroup`, `Frame`, `Archive`. There's no ×: Esc clears the selection (SEL-006).
- **ASK-036** Once an ask went, the field empties. The selection stays when the text went into a session (the field keeps the keyboard) and after an ask that went to Claude's pick (ASK-044); on a server board it clears when a new session got context. When it couldn't go (a toast says why), what's typed stays.
- **ASK-037** The prompt bar stays as it was (spec 11 BAR): it still takes what's picked as context (BAR-024, ASK-015…ASK-017), and its `/view` and `/note` work as before; only `/` typed on the board with something picked goes to the selection bar now (ASK-024).
- **ASK-038** The send button's tooltip says what Return does: `Send to “<title>” (Return)` into a session, else `Start session (Return)`.
- **ASK-039** Nothing in this part asks Claude to pick an outcome, answers in a bubble or changes the board: those are parts 3, 5 and 6.

## Part 3 · The answer bubble and Claude's pick

A quick question gets a quick answer beside what's picked, instead of a new session card. On send, a quick Haiku call picks what the ask becomes, Answer or Session, and a chip in the bar shows the pick and runs the ask again the other way. An answer comes from a Claude session kept off the board, in a bubble beside the selection, with a reply line, `Keep as note` and `Open as session`. The approved mocks are scenes 1, 2, 4 and 5 of "Selection asks: design". Part 6 adds Change, the pick's third outcome (ASK-080).

Sources: `crates/nodus-capture/src/ask.rs` (the pick: its prompt, schema and reading, beside the bubble's route in `bubble.rs`, whose run it shares), `crates/nodus-domain/src/ask.rs` (`AskKind`, `AskPick`, the node's `answerBubble`, the session's note, `turn_answers`), `crates/nodus-board/src/answers.rs` (`start_answer`, `show_answer`), `crates/nodus-ui-board/src/board/answer.rs` (the ask's run, `resolve_pick`, `switch`, `bubble_turns`, what the bubble does), `crates/nodus-ui-board/src/board/overlays/answer.rs` (the bubble, `bubble_origin`), `crates/nodus-ui-board/src/board/overlays/selection.rs` (the chip).

### Claude's pick

- **ASK-040** Return in the selection bar's field (or its send button) goes to Claude's pick (`ask_outcome`, ASK-030) unless one live Claude session is picked alone, which still gets the text (ASK-032). The field empties at once (ASK-036); what was asked stays with the ask, with what was picked, the box round it, where a card goes beside it (ASK-031) and the context as it was (ASK-003), whatever is picked later.
- **ASK-041** The pick is the board bubble's quick headless call (BUBBLE-020): `claude -p` on Haiku, with no thinking, tools or MCP servers, outside any repository, with its own system prompt and schema: `kind` (`answer` or `session`; `change` too since part 6, ASK-080), `model` (`haiku`, `sonnet` or `opus`) and `reason`, a short line for the user. The prompt is `Project: <name>`, `Picked: <what>` (each kind counted as ASK-015 counts, `3 notes, 1 session`; `nothing that goes to Claude` with none) and the text in triple quotes. Answer is for questions about what's picked (what it says, what the things have in common, a summary, which first, an explanation); Session for work to do and asks to act on what's picked (`fix the first one`); when torn, Session, and the larger model. Each ask runs on its own, and gives up after 30 s.
- **ASK-042** Claude's answer is read as the bubble's (BUBBLE-022): a kind it didn't name is Session, a model it didn't name Sonnet. The ask runs on the model picked, with Claude Code's own effort. With no pick (the call failed, Claude Code isn't installed, or 30 s went by), it's a Session on the model and effort Settings give new sessions (MODEL-022), as part 2 started one.

### The chip

- **ASK-043** Once an ask goes to the pick, the bar has a chip, `Answer · Session`, between the field and its send button: both segments unlit while Claude picks (✦ twinkles meanwhile), then the one the ask ran as lit in the accent over 250 ms. The lit segment's tooltip is Claude's reason; the other's says `Ask it again as a session` (`… an answer`). The chip stays live until the next ask, or until what's picked isn't what was picked when it was asked; the bar going and coming back over the same things (a drag, a pan) keeps it.
- **ASK-044** After an ask that went to the pick, the selection stays, whatever it became, so the chip stays live: a Session no longer clears it (ASK-031, ASK-036).
- **ASK-045** A click on the unlit segment runs the same ask again that way, on the same model, and the field keeps the keyboard. Answer to Session closes the bubble, its session archived (ASK-062), and starts the card. Session to Answer archives the card the ask started, without asking even while it runs, and opens the bubble. Clicked while Claude still picks, the ask runs that way on Settings' model, and the pick is dropped when it comes. A card still starting when the ask is switched to Answer is archived once it has; one starting when the chip goes (another ask, another selection) stays.
- **ASK-046** Session starts the card as part 2 does (ASK-031): 720×750, expanded, in auto mode, beside what was picked, with `parents`, its name and the sticker note (BAR-027), its first prompt the context as it was when asked.

### The answer bubble

- **ASK-050** Answer starts a Claude session kept off the board, as the coordinator's are (COORD-004): its node is in the board's cards (`answerBubble` in `extra`) but isn't drawn, isn't counted in the board's sessions, doesn't notify, isn't a coordinator's member (COORD-003) and isn't in `list_sessions`. The title bar's running count includes it, as it does a doc's Claude.
- **ASK-051** Each time it starts while it's off the board, it gets a note after its system prompt (`--append-system-prompt`): its reply shows in a small bubble, so a few short sentences or a short list in Markdown, no headings; look first (what was picked, the board tools, the repository), for itself and in the foreground (no subagents or background tasks); change nothing; say when the ask needs work done, since the user can open it as a session; ask in words, not with forms.
- **ASK-052** Its first prompt is ASK-003's (the context as it was when asked, then the text), its name the text's first line (64 units), `parents` the sessions picked; expanded and in auto mode, on the pick's model (ASK-042), its spot beside what was picked (ASK-031) for when it's shown.
- **ASK-053** The bubble, 360 px wide, sits right of the box round what was picked, 12 px away and lined up with its top; with no room there, left of it; with no room on either side, under it, lined up with its left. It always keeps 8 px inside the canvas and clear of the prompt bar's row at its foot, follows pan and zoom, and rises in from 8 px below over 220 ms (`--ease-out`).
- **ASK-054** Its head is ✦ and `Claude` in Claude's colour, with ✕ (`Close (Esc)`) at its right; then its turns, the reply line, and `Keep as note` and `Open as session`. Answers are drawn as the chat draws Claude's words (CHAT-009): Markdown, code coloured, selectable.
- **ASK-055** Its answers are read from its session's transcript every 400 ms while it's up (CHAT-018's reading): for each prompt that starts a turn (not a form's answers or one sent while Claude worked), the words Claude ended the turn with: its text after its last tool call, chart or form, the pieces joined, or the API error the turn ended on.
- **ASK-056** While Claude works on an answer it shows the board's thinking look (MOTION-034): the sparkle twinkling beside words the light passes through, `Reading the 3 you picked…` (`Reading the note you picked…` for one thing) for the first answer and `Thinking…` for each reply; still in parity shots and under reduced motion.
- **ASK-057** The last question is thought about while its session works, and until it's been seen at work since the question went while its process runs; then it shows its answer, or `No answer.` when the turn ended with no words or the process went first. A session waiting on the user shows `Claude needs you. Open it as a session to answer.` Not seen at work 15 s after the question (a folder trust check in its terminal, say), it adds `Claude hasn’t started on it yet. Open it as a session to see why.` under the thinking. One that couldn't start shows `Couldn’t start Claude: <why>`.

### Following up

- **ASK-058** The reply line (`Reply…`, with a send button) sends its text into the same session as the next question (SESS-141…145): Return (no modifiers) or the button. Nothing happens while Claude works on the last question or waits on the user, or before the session has started. A send that fails takes the question back, with a toast. Esc in it closes the bubble (ASK-063).
- **ASK-059** Questions and answers show in turn, each question in the secondary text colour, those after the first under a hairline. The turns scroll inside 340 px, the newest kept in sight as it comes.

### Keep, open, close

- **ASK-060** `Keep as note`, once the last question's turn is over with an answer: that answer, its Markdown marks taken off (CARD-027), becomes a yellow note where the bubble's top left was, 320 wide and as tall as its words need, between a note's height and 640; then the bubble closes (ASK-062).
- **ASK-061** `Open as session`: the session comes onto the board, its card beside what was picked as ASK-031 places a card, as the coordinator's `Show on board` does (COORD-051); the board moves to it and selects it, and the bubble closes, its session kept.
- **ASK-062** The bubble stays until ✕, Esc or a new ask. Closing it archives its session, where it stays as an ordinary card (as RAIL-142 makes a rail's), or leaves the board when nothing was said in it (SESS-091). A bubble closed before its session started has the session archived once it has.
- **ASK-063** Esc on the board closes the bubble after the ring and following (BOARD-160) and before the ink and the selection; Esc in the reply line closes it too. The keyboard goes back to the board when the reply line had it.
- **ASK-064** A bubble's session left off the board (the app quit, or the board went, while it was up) is archived the next time the board opens.
- **ASK-069** On a server board there's no Answer yet: an ask goes straight to a new session as part 2 started it, with no pick and no chip.

## Part 6 · Change in the ask

Before this, Claude's pick made an ask an answer or a session, so an ask to rearrange what's on the board started a session card. Now the pick can make it a Change: Claude changes the board at once with the board tools (04 TOOL-122…TOOL-128), what it changes glows (09 BOARD-196), the whole ask is one ⌘Z step (BOARD-197), and a pill over the board says what changed. The approved mocks are scenes 3 and 5 of "Selection asks: design".

Sources: `crates/nodus-capture/src/ask.rs` (the pick), `crates/nodus-domain/src/ask.rs` (`AskKind::Change`, the node's `askChange`, `CHANGE_NOTE`), `crates/nodus-board/src/change_words.rs` (the pill's line), `crates/nodus-board/src/drawing.rs` (`turn_of`, `turn_change`, `take_back`, `version`), `crates/nodus-ui-board/src/board/ask_change.rs` (the change's run, `change_turn`, the pills), `crates/nodus-ui-board/src/board/answer.rs` (`switch`), `crates/nodus-ui-board/src/board/overlays/selection.rs` (the chip and the pill).

### Claude's pick

- **ASK-080** Claude's pick (ASK-041) can make an ask a Change: its schema's `kind` is `answer`, `change` or `session`, and a `change` it names is read as Change (ASK-042 reads the rest as before). Its system prompt says Change is for asks to rearrange, sort, tidy, recolour, label, link, group, frame or clear what's on the board, not for work in the code, and Session for work in the code; when torn between Answer and another, the other, and between Change and Session, Session. For the model: Haiku for one simple change to the board (a colour, a move), Sonnet for a change that needs reading what's picked first or takes several steps.
- **ASK-081** The chip is `Answer · Change · Session` (ASK-043), each segment as wide as its word. An unlit Change segment's tooltip says `Ask it again as a change`; a lit one with no reason from Claude, `Asked as a change`.

### The change

- **ASK-082** Change runs the ask in a Claude session kept off the board, as Answer does (ASK-050: `answerBubble` in its node's `extra`, so it isn't drawn, counted, notified or listed, and the title bar's running count includes it), with `askChange` in its `extra` too. It starts as ASK-052 says: its first prompt the context as it was when asked then the text, its name the text's first line, `parents` the sessions picked, expanded, in auto mode, on the pick's model, its spot beside what was picked. Like Answer, it isn't on a server board (ASK-069).
- **ASK-083** Each time it starts while it's off the board, it gets a note after its system prompt (`--append-system-prompt`, `CHANGE_NOTE`): make the change now with the board tools (`change_board`, `update_note`, `create_note`, `draw_on_board`, `create_frame`), on what was picked or anything else the ask names, looking first (`list_board`, `look_at_board`) when it needs to; don't ask first, since what it changes glows and one ⌘Z takes it all back; change only the board (no edits to files, no commands that change things, no new sessions or views); in the foreground (no subagents or background tasks); stop without describing the change, since a line on the board says it; when the ask can't be done on the board, or is a question, answer in a few short sentences in Markdown, with no headings, shown in a bubble; ask in words, not with forms.
- **ASK-084** While it runs, ✦ in the bar twinkles, as while Claude picks (ASK-043), and is still under reduced motion and in parity shots. The board looks at its session every 400 ms. Its turn goes on while it works, and until it's been seen at work (its first change counts as seen); it's **over** once, seen at work, it's done or its process went, or when its process went 3 s or more after it was asked without being seen at work; it's **stuck** once, seen at work, it waits on the user, or when it hasn't been seen at work 15 s after it was asked.
- **ASK-085** What it changes glows as any session's board tools' changes do (BOARD-196), and its turn is one step in ⌘Z's history (BOARD-197), which the change knows by its turn's mark from its first change (`BoardHistory::turn_of`). Rails a tool moved, resized or renamed (`change_board`) are now in its change (`Change::between_states`), so they glow and go back with the rest.

### When its turn ends

- **ASK-086** When its turn is over and its step is still in the history (`turn_change`), the pill says what the step changed, in one line read off the step, not from Claude's words (`change_words`): up to three phrases, in the order moved, resized, made `<colour>` (`recoloured` when things went to different colours), restyled, renamed, rewrote, added, grouped, ungrouped, archived, restored, removed, then ` and more` when there are others. Each phrase counts what it was done to by kind (`2 notes`, `1 card`, `2 notes and 1 card`; `3 things` for three kinds or more, and for two kinds in a line of several phrases), or says `them` or `it` when it was done to just what the phrase before was. A card archived or restored isn't said as moved too. A change no phrase names says `Changed <n> things`. So: `Moved 2 notes and made them green`, `Moved 2 notes and archived 1 card`, `Made 1 shape green`. The session then goes to the archive as a closed bubble's does (ASK-062), without asking.
- **ASK-087** The pill takes the toast's place (BAR-032, BOARD-139): one at a time with it, at the top of the bar's column. It's `✦` in Claude's colour (semibold), the line, then `· ⌘Z takes it back` (`Ctrl+Z` off macOS, `keys()`), on one line: when it's too long the line is cut with `…`, never the hint. Max-width as the toast's, padding 6px 12px, fully round, bg-elevated with a 1px border-strong, SH-LG, UI 12px text-secondary; it pops in from 8px below over 300 ms (EASE-OUT) and sinks away as the toast does (MOTION-011). It stays 8 s, or until anything else goes into the board's history (a gesture, another session's turn, ⌘Z, ⇧⌘Z), when its hint would no longer be true (`BoardHistory::version`). ⌘Z taking a change's step back shows `✦ Took the ask back · ⇧⌘Z does it again` (`Ctrl+Shift+Z`), and ⇧⌘Z making it again shows its line with `· ⌘Z takes it back` again, for the last eight asks that went as changes. The bar's field keeps the keyboard after an ask, so ⌘Z and ⇧⌘Z in it while it's empty are the board's (BOARD-159); with words in it they're the field's own.

### Switching the chip

- **ASK-088** A click on the chip's unlit segment (ASK-045) first undoes what the ask did as it ran, then runs it again that way, on the same model. From Change, its step comes out of the history wherever it is, whatever the user did since, and goes off the board field by field as ⌘Z would put it (BOARD-193), with nothing to redo (a step ⌘Z had taken back already leaves the redo list instead); a session still at work is archived, which stops it, and one still starting is archived once it has; a bubble it opened (ASK-089) closes, its session archived. From Answer, its bubble closes (its session archived); from Session, the card it started is archived (ASK-045). Clicked while Claude still picks, Change runs at once on Settings' model (ASK-045).

### Words instead of a change

- **ASK-089** When its turn is over having changed nothing (it answered in words), or it's stuck (ASK-084), the answer bubble shows its session as part 3's does (ASK-053…ASK-063): its words as the answer, `Claude needs you. Open it as a session to answer.`, or the thinking look with `Claude hasn’t started on it yet. Open it as a session to see why.`; the reply line goes on in the same session, `Keep as note` and `Open as session` work, and closing it archives the session. With another ask's bubble up, the session goes to the archive instead. A session that couldn't start shows a toast, `Couldn’t start Claude: <why>`.

### And

- **ASK-090** A new ask doesn't stop a change still at work: it carries on, glows, and its pill shows when its turn ends. What a change takes off the board (cards it archives, things it deletes) leaves what its ask picked, as it leaves the selection, so the chip stays live over what's still picked (ASK-043).

## Not covered yet

- Part 7 above (parts 4 and 5 are 09 BOARD-191…BOARD-197 and 04 TOOL-122…TOOL-128).
- **Answers and changes on a server board** (ASK-069): their sessions can't be kept off the board there yet.
- **A change's later turns**: once a change answered in words, its bubble's replies can change the board too; that glows and is a step, but no pill says so (ASK-089).
- **A trust check** in a bubble's session is answered by opening it as a session (ASK-057); the bubble can't show it itself.
- **Tickets on a rail** can't be picked, so they don't go (ASK-008).
- **A link selected on its own** (LINK-012) isn't sent (ASK-011).
- **Frames the picked things are in** but that aren't picked whole don't go (ASK-010).
