# 14 · Shapes, pictures and links

Added after 1.0.8; 0.9.4 had none of this. It makes the board work like Claude Whiteboards: things on it move freely, and arrows tie them together. The board tools that let a session draw are spec 04's TOOL-101…TOOL-110; after 1.0.17 a session also sees the board as a picture, puts up pictures from files and draws ink (TOOL-111…TOOL-114). After 1.0.37 (feedback #25, #21's shapes, #23) shapes grow with their words and are made from each other's edges, there are three more kinds, a bar over the selected shape or link styles it, links are curved again, and a drag lines things up (TOOL-115, BOARD-190).

Sources:
- `crates/nodus-domain/src/board.rs` (`ShapeKind`, `BoardShape`, `LinkEnd`, `BoardLink`)
- `crates/nodus-board/src/routes.rs` (where a link runs)
- `crates/nodus-store/src/records.rs` (how `state.json` keeps them), `state.rs`
- `crates/nodus-board/src/shapes.rs` (checks, saving, pruning), `drawing.rs` (the undo history)
- `crates/nodus-core/src/board.rs` (`save_shapes`, `remove_shapes`, `save_links`, `remove_links`, `save_image`, `import_image`)
- `crates/nodus-board/src/shapes.rs` also has the outlines (`outline`, `words_box`, `fitted_height`) and where a shape made from an edge goes (`place_beside`, `place_at`)
- `crates/nodus-ui-board/src/board/shapes.rs` (the canvas's side), `images.rs`, `cards/shape.rs` (drawing a shape), `overlays/ink/links.rs` (drawing links), `overlays/ink/{input,dock,ops,draw}.rs` (the tools), `overlays/ink/edges.rs` (making things from an edge), `overlays/ink/toolbar.rs` (the bar), `theme/tokens.rs` (the shapes' palette)

## Summary

A **shape** is a thing on the board, like a note: a rectangle, ellipse, diamond, database, input/output or hexagon with words in it, words on their own, or a picture. It is a node in the board's scene (09), so it is selected, marquee'd, dragged, multi-dragged and resized with the cards, notes and views. A **link** is an arrow from one thing to another: an active card, a free note, a view or a shape, or a loose point. Links run between the boxes as drawn, so they follow anything that moves. Ink (11) stays as it was: marks over the board, not things on it.

## Data

- **SHAPE-030** A board's `shapes` and `links` sit in `state.json` beside `ink`, as objects keyed by id, oldest first. They're left out while empty, so a board without any is written byte for byte as before. A record this version can't read, such as a newer version's kind of shape or an emoji sticker from before they were taken out (SHAPE-005), is kept as it was and written back. It isn't drawn, and it doesn't make `state.json` unreadable (`Records`). A server board's snapshot leaves such a shape out in the same way, so a server on another version can't make its board unreadable.
- `BoardShape { id, kind: rect|ellipse|diamond|cylinder|parallelogram|hexagon|text|image, x, y, w, h, color: <ink colour>, text?, image?, by?, createdAt, fill?: soft|none, edge?: solid|dashed|none, textSize?: s|m|l, bold?: bool }`.
  - The three kinds after `diamond` and the four style keys were added after 1.0.37. A style key is left out while it's the usual one (soft, solid, m, true) and a value this version can't read is taken as the usual one. An older version keeps a shape of a kind it doesn't know unread (SHAPE-030), and the style keys as fields it doesn't know.
  - `text` holds the words.
  - `image` is a picture's file name in `<userData>/board-images/`: a plain name, never a path.
  - `by` is the session that drew it with its board tools.
  - Saved shapes are checked. Sizes are rounded into 16–4000 board units and positions rounded. Words are kept up to 2000 UTF-16 units. A picture needs its file. A board keeps at most 2000 shapes.
- `BoardLink { id, from: LinkEnd, to: LinkEnd, color, label?, by?, createdAt, route?: curved|elbow|straight, startHead?, endHead?: none|arrow|open|dot|bar, dashed?: true, labelAt?, moreLabels?: [{text, at}] }`, `LinkEnd { node?, x, y }`.
  - An end holds the id of a card (its session id), a note, a view or a shape. Without one it's loose at `x, y`.
  - The keys after `createdAt` were added after 1.0.37 and are left out while they're the usual ones: curved, no head at `from`, an arrowhead at `to`, solid. A value this version can't read is taken as the usual one; an older version keeps them as fields it doesn't know and draws the link as it did.
  - Labels: `label` is the first, `labelAt` (0…1 along the link from `from`, 0.5 when left out) where it sits, and `moreLabels` the rest, each `{text, at}`. So an older version still shows and edits the first. Each is kept up to 200 units, `at` rounded to thousandths and kept 0.05 from the ends; empty ones go, and a link keeps at most 12.
  - A link with both ends on the same thing isn't kept. A board keeps at most 2000 links.
- **SHAPE-031** A link goes when what holds one of its ends goes: a shape or note deleted, a card removed, and anything gone when the board next loads (a deleted view). A link to an archived card is kept but not drawn until the card comes back.

## Shapes

- **SHAPE-001** Shapes are nodes, oldest first, after the views and before the free notes. They draw at z 0. Every one is draggable and selectable.
- **SHAPE-002** The dock's **Shape** tool (key `R`, in the place of 1.0.7's ink rectangle) draws the kind picked, from corner to corner. Shift keeps it square, or a circle. A press that moves less than 8 screen px puts one down at its usual size, centred on the press: 180×96 for a rectangle, ellipse, input/output or hexagon, 160×112 for a diamond, 160×104 for a database, scaled by `sizeAt(zoom)` so it looks the same size at any zoom. The new shape has the shapes' colour (SHAPE-017). It's selected with its words open for writing, and the tool goes back to the Pointer.
- **SHAPE-003** Pressing the Shape button takes up the tool with its picker out, to its right: Rectangle, Ellipse, Diamond, Database, Input / output, Hexagon (the last three after 1.0.37), the current one shown on. Pressing the button again puts the picker away, as does a press anywhere else or Esc. The button's icon is the current kind's. `R` takes up the tool without the picker.
- **SHAPE-004** **Text** (no key) puts down words on their own, 240×40 (scaled), the line centred on the press, open for writing. The tool goes back to the Pointer. Words left empty go.
- **SHAPE-005** Emoji stickers were taken out after 1.0.33 (feedback #17). From 1.0.9 the dock had a **Sticker** tool (`S`) that stamped an emoji from a picker of 16, and the board tools had a `sticker` kind. Now the dock has no Sticker button, `S` does nothing on the board, and `draw_on_board` refuses `sticker` as it refuses any kind it doesn't know (TOOL-103). Stickers already on a board stay in `state.json` but aren't drawn (SHAPE-030), and a link to one is kept and isn't drawn either (LINK-003).
- **SHAPE-006** **Add a picture…** (the dock button under Text) opens the system's file picker for several files. PNG, JPEG, GIF and WebP files go up in the middle of the view, each 32 units (scaled) down and right of the one before.
- **SHAPE-007** ⌘V (Ctrl+V) on the board with a picture on the clipboard and no copied notes puts it up at the pointer, or the view's middle.
- **SHAPE-008** Picture files dropped on the board, over cards and notes too, go up where they're dropped.
- **SHAPE-041** On a server board (hosted Nodus, added after 1.0.12), a picture added by SHAPE-006…SHAPE-008 is uploaded to the server (`PUT /api/uploads`), which picks its name, and the shape holds that name; the bytes are kept here too, in `server-files/<server>/<name>`. A picture the board has but this app hasn't is fetched once with `GET /api/files/<name>` when it's first drawn, and the board redraws when it's in; until then, and while the server is away, it draws as a picture not yet loaded. Adding a picture while the server is away fails, as every change to a server board does (SRV-163, SRV-028).
  - Other files are left out.
  - A picture is copied into `board-images` under a new name, then shown at its own proportions (read from its header), its longer side at most 480 units (scaled) and never larger than it is.
  - Files aren't removed when their shape goes, so ⌘Z can bring it back.
- **SHAPE-010** Dragging moves shapes with the rest of the selection. A shape dropped on the archive or the note pad goes back to where it was. Moves are saved rounded and glide as notes do (⌘Z, a session's moves).
- **SHAPE-011** Selected, a shape resizes from its edges and corners as a note does (NOTEUI-025): 9px handles, down to 16 units.
- **SHAPE-012** Double-click, Return (the one shape selected) or the menu's **Edit text** writes in a rectangle, ellipse, diamond or text.
  - Esc, ⌘Return, or leaving the field puts the words in, and the board takes the keyboard back. Keys, presses and the wheel stay in the field meanwhile.
  - A box's words are centred, the UI font at 15/21, semibold, in the theme's text colour, in its words' box (`words_box`): 12 units in from its edges; a diamond's middle half; an ellipse's middle 72%; an input/output's and hexagon's clear of their slants and points; a database's under its lid.
  - Text on its own is 18/24 semibold in its colour's words tone (SHAPE-013).
  - After 1.0.37 the words' size is the shape's text size, small 13/18, medium 15/21, large 20/27 (on their own 14/19, 18/24, 24/31), and semibold unless it's set plain (400).
- **SHAPE-013** Shapes have a palette of their own, apart from the pen's, picked for each theme (added after 1.0.32; until then a shape was its ink colour, outlined in it over a 14% tint). Each colour has a fill, an edge and a words tone:

  | Colour | Light: fill / edge / words | Dark: fill / edge / words |
  |---|---|---|
  | Graphite | `#ffffff` / `#c4c4ca` / text | `#2c2c30` / `#5c5c63` / text |
  | Red | `#fde4e1` / `#ef7f75` / `#d0342a` | `#432826` / `#c4625a` / `#ff7f75` |
  | Orange | `#feecd6` / `#f2a94a` / `#b86a0a` | `#43341f` / `#c99447` / `#ffb347` |
  | Green | `#e1f4e4` / `#62bd77` / `#25893b` | `#223a28` / `#58a86a` / `#5fd677` |
  | Blue | `#e1edfe` / `#5f99ef` / `#0a66d6` | `#213450` / `#5389d6` / `#5aa5ff` |
  | Purple | `#efe4fb` / `#b383e4` / `#9447c4` | `#382a48` / `#9c72c6` / `#cc84f2` |

  A rectangle (6-unit corners), ellipse, diamond, database (a lid 2×min(11, 14% of its height) tall, its front drawn too), input/output (its top min(22, 15% of its width) right of its bottom) or hexagon (points min(45% of its height, 20% of its width, 26) out) is filled with its fill and edged 2 units in its edge, inside its box, from the shared outline (`nodus_board::shapes::outline`, which `look_at_board` draws too). After 1.0.37 a shape's fill may be none (no fill) and its edge dashed (dashes 3 and gaps 2.5 times the edge's width) or none. A picture is shown whole (`contain`) with 8-unit corners and a small shadow. Selected or being written in, a shape has a 1.5px accent ring 3 units outside its box, a rectangle's ring rounded 9 units to follow its corners.
- **SHAPE-015** Picking a colour in the palette also recolours the selected shapes and the selected link, as one change.
- **SHAPE-016** The minimap draws shapes in their edge colour.
- **SHAPE-017** New shapes, words and arrows take the shapes' colour, which is kept apart from the pen's (INKUI-004): Graphite at first, then the colour last picked for them, app-wide and across restarts (key `nodus.shapeColor`). The palette works on it while the Shape, Arrow or Text tool is out, or the Pointer has shapes or a link selected and no ink stroke; its button then reads **Shape colour** and its dot and swatches show the shapes' edge colours. Otherwise it works on the pen's colour, as before.
- **SHAPE-020** ⌫ / Delete deletes the selected shapes with the cards, notes and views selected beside them, and every link they held, as one change.
- **SHAPE-021** The eraser takes shapes it passes over (within 6 screen px of the box) and links it passes over (within 6 screen px of the curve), with the ink, as one change. A shape's links go with it.
- **SHAPE-022** A shape's right-click menu: **Edit text** (↩, for the kinds with words), then **Delete** (⌫), or **Delete N shapes** for a selection.
- **SHAPE-040** ⌘Z / ⇧⌘Z take back and redo shape and link changes with the ink's, in the board's one history of 100 steps, where everything else the user changes is too (INKUI-021, 09 BOARD-159, BOARD-191). A shape or link goes back one by one, only what the step changed on it (09 BOARD-193), so things a session drew in the meantime, and what it changed on the same shape, stay. An empty text shape that goes as it's put down leaves no step.

## Links

- **LINK-001** A link runs between the boxes of what holds its ends, as drawn now, the way it's set to (`route`, after 1.0.37):
  - **Curved**, the usual: the lineage edge's Bézier (BOARD-029, BOARD-030), from the middle of the side of each box facing the other's middle, each by its own proportions. To a loose point it leaves the side facing the point and comes in as if from the opposite side; two points are a straight line. It's drawn in 32 pieces. Links were curved until 1.0.32 and from 1.0.38 again (feedback #23); a link without a `route` is curved.
  - **Straight**: from the edge of one box to the edge of the other, each aimed at the other's middle.
  - **Elbow**: in straight runs at right angles with bends rounded 10 units (less where a run is short), as 1.0.33…1.0.37 drew every link:
  - Two boxes at least 24 units apart one way: from the side of one to the facing side of the other. Straight across where their facing sides share 16 units or more (at the middle of the two boxes' middles, kept 8 units inside what they share); else a step halfway between them.
  - At least 24 units apart both ways: one bend, out of the side facing along the longer way and into the other's top or bottom (or out of the top or bottom and into a side).
  - Closer than that: as for the way they're further apart; overlapping: straight between their edges.
  - A box and a loose point: out of the side facing the point (the box's proportions decide which, as BOARD-029's do), straight when the point is level with that side, else one bend. Two points: a straight line.
- **LINK-002** Drawn above the cards and under the ink's strokes, 1.75 units wide (the accent when selected), dashed 6 and 4 when `dashed`, with a filled 10-unit arrowhead at `to`. A Graphite link is a quiet grey (`#a3a3aa` light, `#74747c` dark); another colour is its shape edge (SHAPE-013). After 1.0.37 each end has its own head: none, an arrow (filled, 10 long and 10 wide; the line stops under it when the run into it is longer than it), open (two 1.75-unit strokes back 10 and 5 out each side), a dot (4 across from its middle, 4 back from the tip) or a bar (12 across the tip, 2 wide). `from`'s is drawn on the line the other way round.
- **LINK-003** It's drawn while both ends are. That leaves out an archived card, a note stuck on a card, and something hidden.
- **LINK-004** A label sits `at` of the way along the link (halfway for the first unless it says otherwise): a chip with round ends in `--bg-elevated`, with a 1-unit accent border while its link is selected or it's being written. Its words are the UI font 13/22 medium in `--text-secondary`, with 10 units each side. A link may have several (after 1.0.37), each its own chip.
- **LINK-005** The selected link shows both ends as handles: 10px circles in its colour around a `--bg-elevated` centre.
- **LINK-010** The **Arrow** tool (`A`) draws a link from what's pressed, or from the spot.
  - While dragging, what's under the pointer that it can hold has a dashed accent box 6px outside it, and a loose end is dashed.
  - On release it holds what's under the pointer, or ends loose there. It has the shapes' colour (SHAPE-017), and the tool stays out. 1.0.7's ink arrows stay as ink.
  - A link drawn from a rail's right port with the Pointer (23 RAIL-024) and let go on nothing it can hold doesn't end loose: it opens `Next after <rail>`, which makes the next rail at its end, held by it (23 RAIL-190…RAIL-192). Changed after 1.0.54: it ended loose there too.
- **LINK-011** A link that reached nothing and moved less than 8 screen px is a slip and isn't kept.
- **LINK-012** With the Pointer, a press within 10 screen px of a link (6 until 1.0.38), or on its label, selects it. On or beside a node (over its box, within 10 screen px or 9 units of it, whichever is further, or on a frame's header or edges; inside a frame is the board) it takes only presses within 6, and the node keeps the rest. This drops the selection of cards, notes, views and ink, and the board doesn't see the press. A press elsewhere drops it. Hovering one shows the pointing hand. Its menu (LINK-022) opens as near.
- **LINK-013** ⌫ / Delete deletes the selected link. Esc lets go of it.
- **LINK-014** Dragging an end handle of the selected link takes that end elsewhere: onto something (boxed while over it) or loose.
- **LINK-020** A double-click on a label, or **Edit label** in its link's menu (the first label, or a new one halfway), writes it in place. Return or leaving the field keeps it, Esc leaves it as it was, and an emptied label goes. After 1.0.37 a double-click on the line itself writes a new label at that point, and a label pressed and dragged slides along its link (within 0.05 of its ends) and stays where it's let go, one step for ⌘Z.
- **LINK-021** The palette recolours the selected link (SHAPE-015).
- **LINK-022** A right-click on a link, over the board or a node: **Edit label**, then **Delete link** (⌫).

## Shapes that grow (added after 1.0.37)

- **SHAPE-050** A shape with words is as tall as they need, never less than it was made or resized to: its words are wrapped to its words' box (SHAPE-012) and it's `fitted_height` tall (a box's words plus 28 units; an ellipse's 1.45 times plus 22; a diamond's twice plus 28; a database's plus 52), grown about its middle. While its words are written the board holds it at that height, so links follow it as it grows; when they're put in, its new height and place are saved with them as one step. A shape that needs more room when its words aren't being written (Claude changed them, its text size or kind changed) is grown and saved at once, without a step of its own. Resizing it smaller than its words need gives way to them as it's let go.

## Made from an edge (added after 1.0.37)

- **SHAPE-060** With the Pointer out and nothing under way, the pointer over an active card, a free note, a view or a shape (not a frame, a tile, a goal or a rail, whose ports do this, 23 RAIL-024) shows a dot out from the middle of each of its sides, 14 screen px out: a ring 10px across, 1.5px of the accent round `--bg-elevated`, at 45% opacity. They stay while the pointer is within 34 screen px of it, so it can reach them, and go while words are being written anywhere on the board, while a drag is under way, and when the thing is under 36 screen px either way. They fade in as they come and out as they go (220ms, `--ease-out`), following the thing as they fade, so moving from one thing to the next fades one set out as the other fades in. The dot under the pointer rises to full opacity and fills with the accent, 15px across, and sinks back when the pointer leaves it (120ms, `--ease-out`); the pointing hand shows, and where a new shape would go is drawn: its outline and a curved line to it, dashed 5 and 4, in the accent at 60%.
- **SHAPE-061** A click on a dot makes a shape on that side. From a shape, it's a copy of it (its kind, size, colour, fill, edge and words' style, no words); from anything else the menu asks which (SHAPE-063). It goes 64 units out from that side, lined up on its middle; where that's taken (16 units round what's drawn, frames aside) it slides along the side a row (its height or width plus 32) at a time, 1, −1, 2, −2, then 64 further out, up to three times; else the first spot. A curved link in the shapes' colour runs from the thing to it. Both are one step for ⌘Z. The new shape is selected with its words open for writing.
- **SHAPE-062** Pressed and dragged, a dot draws a link (LINK-010's look): let go on something it can hold, it holds it and is selected; let go on nothing (8 screen px or more from where it went down), a shape goes there, its side facing the thing at the pointer and middled on it (SHAPE-061's copy, or the menu).
- **SHAPE-063** The menu: a frosted panel like the dock's pickers, 3 across and 2 down, 30px buttons with each kind's icon (Rectangle, Ellipse, Diamond, Database, Input / output, Hexagon, tooltips naming them), and a caption, `Add a shape`, or the name of the kind under the pointer, whose preview it then shows. It sits beside where the shape would go: under or over it for a side to the left or right, else right or left of it; on the canvas and clear of the prompt bar's row at its foot (96px). A kind picked makes it (SHAPE-061). A press anywhere else, or Esc, puts it away.
- **SHAPE-064** With one card, note, view or shape selected, ⌥ and an arrow key do what a click on that side's dot does. While a shape's words are being written, ⌥ and an arrow key put them in and go on to a new shape on that side, open for writing, so a flow can be typed out; in a shape's field they're bound over the field's moves by word.

## The bar over a selection (added after 1.0.37)

- **SHAPE-070** With the Pointer out and nothing under way, one shape with words selected and nothing else (no ink stroke), a bar shows 12px above it, or under it when there's no room: a frosted row of 28px buttons, 2px apart, separators 9px wide. Each change it makes is one step for ⌘Z.
  - **Shape** (a body's kind, with a chevron): a row of the six kinds; one picked changes its kind and keeps the rest.
  - **Colour**: a swatch of its fill ringed in its edge; a row of the six colours, which picks the colour as the palette does (SHAPE-015, SHAPE-017).
  - **Fill and edge** (a body's): Fill: Soft, None; Edge: Solid, Dashed, None.
  - **S**, **M**, **L**: its words' size. **B**: semibold or plain.
  - Then a separator and **✦** (Claude's sparkle, tooltip `Ask Claude (/)`), last (added after 1.0.46, 26 ASK-033): it turns the bar into the selection bar's field in place, the style buttons going and the field coming with the keyboard, as `/` does; Esc turns it back. The two bars never show at once.
  - Words on their own have Colour, the sizes, B and ✦.
- **LINK-030** With a link selected, the same bar shows over its middle (20px above it), else under it, else beside it, else above or under it and its ends, wherever it covers nothing on the board: **Curved**, **Right angles**, **Straight**; **Start** and **End**, each with a row of the five heads; **Solid**, **Dashed**; **Colour**; **Add a label**, a new label where its link has most room (halfway, else 0.3, 0.7, 0.2, 0.8 along), open for writing.
- **SHAPE-071** A pop-out opens under its button and goes with a press on the board, Esc, a pick, or the button again. Bars and pop-outs keep 8px inside the canvas and clear of the prompt bar's row.

## Keys

`R` Shape, `A` Arrow (with the board's usual guards, INKUI-002). ↩ writes in the one selected shape. ⌫ deletes selected shapes and the selected link. ⌘Z / ⇧⌘Z (SHAPE-040). ⌥ and an arrow key make a shape from the one thing selected, or from the shape being written in (SHAPE-064).

## Known limits

- A view's live page is a native webview (decision D3), so a shape or link crossing over a view is hidden under its page while the page is live.
- Shapes aren't copied by ⌘C.
