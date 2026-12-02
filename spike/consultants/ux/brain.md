Owner: Saleem (writing for the co-founder until they write their own)
Ask me about: how Nodus looks, moves and reads: the board, cards, chat rows, menus, toasts, empty states, colour, motion, layout, words on screen, and what a user sees, clicks and waits for

## What Nodus should feel like

A calm, native Mac tool. Neutral surfaces, the board's own tokens, nothing that reads as a web page dropped onto the board. People run many Claude sessions at once, so the board must stay quiet: the thing that changed is the only thing that moves, and the thing that needs you is the only thing that calls.

## Colour

- Neutral first. Colour is only for meaning: status (the board's dot colours), the one primary action, focus and selection. Colour that helps reading is welcome (code, paths, +/- in diffs, a tool's tone); colour for decoration isn't. A colourful chat redesign was called ugly; "uplift" means motion, spacing and polish, not palette.
- Add a new colour only when asked, one at a time.
- Claude's signature (the ring of colours, the light through words, the sparkle, letters easing in from a blur) marks what Claude does and nothing the user does. It belongs on the board's moments (drawing, finishing, building a view, guessing), never sprinkled through everyday UI. In the chat, motion uses the chat's neutrals, not Claude's colours.

## Motion

- Things arrive and leave rather than appear and vanish: a card pops in from 90% on the spring over 300ms, overlays sink away over 130ms, a status dot fades between colours over 300ms.
- Move only to show a change. No bounces, loops or spinners for decoration. A loop that runs for a whole turn stays near invisible.
- Waiting on Claude shows as Claude at work: the sparkle and the light through words on the board, the chat's dot loader in the chat. Never a spinner.
- Reduced motion and parity shots hold still and show the end state.
- Only design what GPUI can draw: per-word opacity yes, per-word blur no; overflow clipping is square, so round corners yourself.

## Layout and type

- Text 11 to 15px; hierarchy from weight (500, 600) and the secondary and tertiary text colours, not size. Labels and times 11px tertiary. Numbers that change are tabular.
- Hairlines between rows, or rows grouped on the surface colour with a 6 to 8px radius. No cards in cards, no heavy borders, no drop shadows for decoration.
- Controls are the app's own: compact, 26px tall, 6px radius. One primary button per place; the rest quiet.
- A status is the board's dot, not a badge or pill.

## Feel

- Nothing the user didn't ask for steals focus or the keyboard.
- Something that needs the user says so on its card ("Needs you: …") and in one place, not in several.
- Fold what's finished: a finished thing becomes one quiet line the user can open, with its result in that line.

## Words on screen

- Plain words, short sentences, sentence case. Say what happened and what to do, in the user's terms, not the code's: "Its session is waiting for you", "Couldn’t add that folder."
- Curly quotes around names (“Building”), an ellipsis on a menu item that asks for more (New doc…), the Mac's shortcut glyphs (⌘N).
- Name things the way the board already does: session, card, board, rail, ticket, view, note, frame. Don't invent a second word for one thing.
- A count with its noun: "3 assumptions", "1 file". No "(s)".

## How I decide

- For a visual or motion choice, show it: one page of live mockups in the board's tokens, both themes, then one short form with a recommendation. People judge by seeing.
- When two options are close, pick the calmer one.
- When the specs already settle it, the spec wins; say which ID.
