//! What the server tells Claude Code: its instructions, and each tool's name,
//! description and input schema, word for word as 0.9.4 has them, with keys
//! in the same order (TOOL-019, Data & formats in spec 04), and the drawing
//! tools added since (TOOL-101 to TOOL-115).

use nodus_domain::{
    FolderColor, InkColor, LinkHead, LinkRoute, SessionModel, ShapeEdge, ShapeFill, ShapeKind, TextSize,
};
use serde_json::{Value, json};

use crate::change::{DOES, LINES};
use crate::drawing::DRAWN_KINDS;

/// The server's name in Claude Code: its tools are `mcp__nodus__<tool>` (TOOL-001).
pub const BOARD_SERVER: &str = "nodus";

/// The protocol version the server answers `initialize` with when the client
/// doesn't ask for one (TOOL-017).
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// The server's instructions, sent with `initialize` (TOOL-017): 0.9.4's,
/// and since then the shapes and links (TOOL-110), looking at the board
/// and drawing on it unasked (TOOL-114), rails (RAIL-135), docs
/// (DOC-137), frames (TOOL-116), making rails (RAIL-151), starting
/// sessions (TOOL-117), making a ticket (RAIL-152), changing what's on
/// the board (TOOL-122) and buttons (31 BTN-050). Claude Code keeps only
/// the first 2,048 characters of them, so the chat's sentences come first
/// (TOOLCHAT-004) and the whole stays under that.
pub const INSTRUCTIONS: &str = "Nodus is the board of Claude Code sessions the user runs this session from. The user reads this session as a chat, which can show more than text. To show a chart, stats, a table or a text layout, call show_visual (or a ```visual block with the same JSON). To ask the user questions, call ask (or use a ```questions block) instead of AskUserQuestion or prose, then end your turn: the answers arrive as their next message. For a mockup, comparison or small tool needing HTML, call show_page to put a page beside your card; the nodus:views skill says how to write one. Prefer show_visual and ask; don't repeat in words what they show. Besides session cards, the board holds sticky notes and views. When the user asks you to put something on the board or note it, use create_note; read their notes with list_notes, and write one unasked only to help them come back to something later. For a view, dashboard, chart or other custom UI, use create_view, which hands the building to its own session; list_views, get_view and update_view find and change views. Pass another project (list_projects) to note tools for its board. Add a project (create_project), archive yourself (archive_self) or start a session or helper (create_session, a card, not a subagent) when the user asks. The board also holds shapes, frames (create_frame), buttons (create_button) and links; list_board shows what is where, and what your card is linked to. look_at_board shows it as a picture, with sketches words can’t describe: look when the user points at something there. Draw with draw_on_board when asked, and on your own when a small sketch, picture or mark says it better: keep it small, near your card. change_board moves, lines up, colours, links, groups, frames or removes anything, update_drawing and erase_from_board drawings; the user’s only when they ask. Rails are work queues (create_rail, list_rails): add_tickets adds tickets, create_ticket one, loose or on a rail. For a spec, plan or doc, call create_doc instead of replying with it. open_doc puts up a file.";

/// The `--mcp-config` for every claude process (TOOL-002). Claude Code expands
/// the `${…}` from the environment `hookEnv` gives it, so the token never
/// shows in a process listing. The path is the session host's `MCP_PATH`
/// (`/mcp`) and the header its `MCP_SESSION_HEADER` (`X-Nodus-Session`).
pub const BOARD_MCP_CONFIG: &str = concat!(
    r#"{"mcpServers":{"nodus":{"type":"http","url":"http://127.0.0.1:${NODUS_PORT}/mcp","#,
    r#""headers":{"Authorization":"Bearer ${NODUS_TOKEN}","X-Nodus-Session":"${NODUS_SESSION}"}}}}"#
);

/// Every session's tools: 0.9.4's six, then the drawing tools (TOOL-101,
/// TOOL-111) with change_board (TOOL-122), create_frame (TOOL-116),
/// create_rail (RAIL-151), create_session (TOOL-117), create_ticket
/// (RAIL-152) and create_button (31 BTN-050).
pub const COMMON_TOOL_NAMES: [&str; 17] = [
    "create_note",
    "update_note",
    "list_notes",
    "list_projects",
    "create_project",
    "archive_self",
    "list_board",
    "look_at_board",
    "draw_on_board",
    "update_drawing",
    "erase_from_board",
    "change_board",
    "create_frame",
    "create_rail",
    "create_session",
    "create_ticket",
    "create_button",
];

/// Every session's rail tools, after the drawing tools (RAIL-130, RAIL-150,
/// RAIL-171).
pub const RAIL_TOOL_NAMES: [&str; 4] = ["list_rails", "add_tickets", "delete_ticket", "mark_ticket_done"];

/// Every session's doc tools, after the rail tools (DOC-136).
pub const DOC_TOOL_NAMES: [&str; 2] = ["create_doc", "open_doc"];

/// A ticket's session's own tool, at the end of its list (RAIL-130).
pub const TICKET_TOOL_NAMES: [&str; 1] = ["finish_ticket"];

/// A rail's brain's own tools, at the end of its list (RAIL-130, RAIL-134).
pub const BRAIN_TOOL_NAMES: [&str; 5] = ["set_needs", "split_ticket", "let_through", "set_pace", "retry_ticket"];

/// A doc's Claude's own tool, at the end of its list (DOC-115, DOC-136).
pub const DOC_CLAUDE_TOOL_NAMES: [&str; 1] = ["reply_to_comment"];

/// Every session's view tools.
pub const VIEW_TOOL_NAMES: [&str; 4] = ["create_view", "update_view", "get_view", "list_views"];

/// Every session's tools that show something in its chat (spec 16).
pub const CHAT_TOOL_NAMES: [&str; 3] = ["show_visual", "ask", "show_page"];

/// An action run's tools, on top of the others.
pub const SESSION_TOOL_NAMES: [&str; 2] = ["list_sessions", "archive_sessions"];

/// A goal's session's tools, on top of the others (GOAL-023).
pub const GOAL_TOOL_NAMES: [&str; 2] = ["goal_update", "goal_finish"];

/// The board coordinator's own tools, on top of the action run's (COORD-032).
pub const COORDINATOR_TOOL_NAMES: [&str; 2] = ["start_session", "message_session"];

/// Allow rules that let a session use every board tool it has without asking
/// (TOOL-003): `--allowedTools`, one argument each, in the order the tools
/// are listed.
pub const BOARD_TOOL_RULES: [&str; 43] = [
    "mcp__nodus__create_note",
    "mcp__nodus__update_note",
    "mcp__nodus__list_notes",
    "mcp__nodus__list_projects",
    "mcp__nodus__create_project",
    "mcp__nodus__archive_self",
    "mcp__nodus__list_board",
    "mcp__nodus__look_at_board",
    "mcp__nodus__draw_on_board",
    "mcp__nodus__update_drawing",
    "mcp__nodus__erase_from_board",
    "mcp__nodus__change_board",
    "mcp__nodus__create_frame",
    "mcp__nodus__create_rail",
    "mcp__nodus__create_session",
    "mcp__nodus__create_ticket",
    "mcp__nodus__create_button",
    "mcp__nodus__list_rails",
    "mcp__nodus__add_tickets",
    "mcp__nodus__delete_ticket",
    "mcp__nodus__mark_ticket_done",
    "mcp__nodus__create_doc",
    "mcp__nodus__open_doc",
    "mcp__nodus__create_view",
    "mcp__nodus__update_view",
    "mcp__nodus__get_view",
    "mcp__nodus__list_views",
    "mcp__nodus__show_visual",
    "mcp__nodus__ask",
    "mcp__nodus__show_page",
    "mcp__nodus__list_sessions",
    "mcp__nodus__archive_sessions",
    "mcp__nodus__goal_update",
    "mcp__nodus__goal_finish",
    "mcp__nodus__start_session",
    "mcp__nodus__message_session",
    "mcp__nodus__finish_ticket",
    "mcp__nodus__set_needs",
    "mcp__nodus__split_ticket",
    "mcp__nodus__let_through",
    "mcp__nodus__set_pace",
    "mcp__nodus__retry_ticket",
    "mcp__nodus__reply_to_comment",
];

fn color_property(description: &str) -> Value {
    let colors: Vec<&str> = FolderColor::ALL.iter().map(|c| c.as_str()).collect();
    json!({ "type": "string", "enum": colors, "description": description })
}

/// Points a note tool at another project's board.
fn project_property() -> Value {
    json!({
        "type": "string",
        "description": "Another project’s board to use, by its id or name from list_projects. Leave out for this session’s own board."
    })
}

/// Every session's tools (`COMMON_TOOLS`).
fn common_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "create_note",
            "description": "Puts a sticky note on the user’s Nodus board, beside this session’s card. Use it when the user asks you to put something on the board: findings, a summary, a plan, a list to come back to; and on your own, sparingly, when a short note would help them come back to something later. A note shows its text as written, so Markdown is not rendered: skip **bold** and # headings, though \"- \" bullets and blank lines read well. Keep each note to one topic someone can take in at a glance, starting with a short line that says what it is about, and write several notes for several topics. Returns the note’s id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "What the note says." },
                    "color": color_property("The note’s colour. Defaults to yellow. Colours can tell kinds of notes apart."),
                    "project": project_property()
                },
                "required": ["text"]
            }
        }),
        json!({
            "name": "update_note",
            "description": "Changes the text or colour of a note on the board. Use it to revise a note rather than writing another beside it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "note_id": { "type": "string", "description": "An id from create_note or list_notes." },
                    "text": { "type": "string", "description": "The note’s new text, in full." },
                    "color": color_property("The note’s new colour."),
                    "project": project_property()
                },
                "required": ["note_id"]
            }
        }),
        json!({
            "name": "list_notes",
            "description": "Lists the sticky notes on the board, the user’s and any Claude wrote: each one’s id, text and colour, and whether this session wrote it.",
            "inputSchema": { "type": "object", "properties": { "project": project_property() } }
        }),
        json!({
            "name": "list_projects",
            "description": "Lists the user’s Nodus projects, each with a board of its own: its id, name and folder, whether it is archived, and which one this session is on. Use it to find the project for a note on another board.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "create_project",
            "description": "Adds a project to Nodus: a folder on this machine, which gets a board of its own. Use it only when the user asks for a new project. The folder is made if it isn’t there yet, and a folder that is already a project gives back that project. Returns the project’s id and name.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The project’s folder, as an absolute path. A leading ~ is the home folder." },
                    "name": { "type": "string", "description": "What to call the project. Defaults to the folder’s name." }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "archive_self",
            "description": "Moves this session into the board’s archive when your current reply ends, and stops it. Its transcript is kept, so the user can pick it up again later. Use it only when the user asks you to archive yourself, and call it as the last thing you do: the session stops as soon as this turn ends.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
    ]
}

fn ink_color_property(description: &str) -> Value {
    let colors: Vec<&str> = InkColor::ALL.iter().map(|c| c.as_str()).collect();
    json!({ "type": "string", "enum": colors, "description": description })
}

fn number_property(description: &str) -> Value {
    json!({ "type": "number", "description": description })
}

fn boolean_property(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

/// One of a set of values, by name (TOOL-115).
fn enum_property<T: Copy>(all: &[T], name: fn(T) -> &'static str, description: &str) -> Value {
    let names: Vec<&str> = all.iter().map(|v| name(*v)).collect();
    json!({ "type": "string", "enum": names, "description": description })
}

/// Where something is: the id of a card, note, view, shape, ink or frame
/// from list_board, or "self", for draw_on_board's ink and look_at_board.
const TARGET: &str = "the id of a card (its session id), note, view, shape, ink stroke or frame from list_board, a key from shapes, or \"self\" for this session’s card";

/// Every session's drawing tools, added after 0.9.4 (TOOL-101 to TOOL-115).
fn drawing_tools() -> Vec<Value> {
    let kinds: Vec<&str> = DRAWN_KINDS.iter().map(|k| k.as_str()).collect();
    let label_items = json!({
        "type": "object",
        "properties": { "text": { "type": "string" }, "at": { "type": "number" } },
        "required": ["text"]
    });
    let point = json!({
        "type": "array",
        "items": { "type": "number" },
        "description": "[x, y] in board coordinates."
    });
    let end =
        "the id of a card (its session id), note, view or shape from list_board, or \"self\" for this session’s card";
    vec![
        json!({
            "name": "list_board",
            "description": "Shows what is on this session’s Nodus board and where: the session cards (one of them this session’s), sticky notes, views and shapes, each with its id and its box (x and y are its top left corner in board units, y growing downward), and the links between them. It lists the user’s frames too, named boxes whose contents move with them (what lies in a frame is what has its centre in its box), and groups, things the user glued together, each as the ids in it, and the ink drawn over the board: pen strokes, arrows, boxes and handwritten words, each with its box, what an arrow points from and to, and what a stroke goes around. linked_to_this_session says in words what this session’s card is linked to and from. The user links cards to show how their work relates, so look there to see which work bears on yours. Use it before drawing on the board, rearranging it or linking things on it; to see the pictures and sketches themselves, use look_at_board.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "look_at_board",
            "description": "Shows this session’s Nodus board as a picture: the cards, notes, views, shapes and links list_board lists, and what words can’t: the pictures on it, the user’s ink (sketches, circles, arrows, handwriting) and how things sit together. Each thing carries a small tag, such as c1 for a card, n2 a note, v3 a view, s4 a shape, p5 a picture, i6 ink, l7 a link and f8 a frame, and tags maps each one to its id for the other board tools. This session’s own card is a dashed outline, so what lies under it shows. Without area or around it shows the whole board; to read small things, look closer with area or around. Use it when the user points at something on the board, asks about a picture or a sketch there, or wants something drawn beside what is there. Returns the picture, the area it shows, its scale (pixels per board unit) and the tags.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "area": {
                        "type": "object",
                        "description": "The part of the board to show, in board coordinates as list_board gives them.",
                        "properties": { "x": { "type": "number" }, "y": { "type": "number" }, "w": { "type": "number" }, "h": { "type": "number" } },
                        "required": ["x", "y", "w", "h"]
                    },
                    "around": {
                        "description": "Shows the space around something instead: the id of a card, note, view, shape, ink stroke or frame from list_board, \"self\" for this session’s card, or a list of them.",
                        "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }]
                    },
                    "margin": number_property("How much room to show around what around names, in board units. Defaults to 240.")
                }
            }
        }),
        json!({
            "name": "draw_on_board",
            "description": "Draws on the user’s Nodus board, as on a whiteboard: boxes, ellipses, diamonds, databases, inputs and outputs, hexagons, words and pictures; links, arrows between them and the cards, notes and views already there; and ink, marks over the board: a circle around something, a line under it, an arrow, a box, words, or a free pen stroke. Use it when the user asks for something drawn, laid out, linked or marked on the board, such as a diagram, a flow, or how pieces of work relate, and on your own when a small sketch, a picture you made (a screenshot, a rendered diagram or chart) or a mark on what you mean would help more than words; keep those small, near your card, and say what you drew. Give shapes’ x and y from the drawing’s own top left: the whole drawing goes in the nearest free spot beside this session’s card, unless at puts it somewhere. Shapes without x and y go in a row, left to right. Outlines can go unfilled, dashed or without an edge, with smaller or bigger words; links curve unless route says otherwise, and can be dashed, with a head at either end and several labels. Ink is placed in board coordinates, or on what it marks. Returns the new shapes’ ids by key (or by their place in shapes, from 0), the new links’ ids, the new ink’s ids, and the area the drawing took.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "shapes": {
                        "type": "array",
                        "description": "The shapes to draw.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "key": { "type": "string", "description": "A name for the shape in this call, for links to point at it by. Its id comes back under it." },
                                "kind": { "type": "string", "enum": kinds, "description": "rect, ellipse, diamond, cylinder (a database), parallelogram (an input or output) and hexagon are outlines with words inside; text is words on their own; image is a picture from a file." },
                                "path": { "type": "string", "description": "An image’s file: the absolute path of a PNG, JPEG, GIF or WebP picture, at most 25 MB. It is copied onto the board." },
                                "text": { "type": "string", "description": "The words in it." },
                                "color": ink_color_property("Its colour. Defaults to graphite."),
                                "fill": enum_property(ShapeFill::ALL, ShapeFill::as_str, "An outline’s fill: soft, a light tint of its colour, or none. Defaults to soft."),
                                "edge": enum_property(ShapeEdge::ALL, ShapeEdge::as_str, "An outline’s edge: solid, dashed or none. Defaults to solid."),
                                "text_size": enum_property(TextSize::ALL, TextSize::as_str, "How big its words are: s, m or l. Defaults to m."),
                                "bold": boolean_property("Whether its words are bold. Defaults to true."),
                                "x": number_property("Its left edge, from the drawing’s left. Give x and y, or neither to put it in the row."),
                                "y": number_property("Its top edge, from the drawing’s top."),
                                "w": number_property("Its width. Defaults to 180 for a rect, an ellipse, a parallelogram or a hexagon, 160 for a diamond, 150 for a cylinder and 220 for text; an image keeps its proportions, at most 480 across by default."),
                                "h": number_property("Its height. Defaults to 90 for a rect, an ellipse, a parallelogram or a hexagon, 110 for a diamond, 100 for a cylinder and 44 for text.")
                            },
                            "required": ["kind"]
                        }
                    },
                    "links": {
                        "type": "array",
                        "description": "Arrows to draw.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "from": { "type": "string", "description": format!("What the arrow starts at: a key from shapes, {end}.") },
                                "to": { "type": "string", "description": "What the arrow points at, given the same way." },
                                "label": { "type": "string", "description": "A few words on the arrow." },
                                "labels": { "type": "array", "items": label_items.clone(), "description": "More words along the arrow, after label: each its text and at, how far along it from from (0) to to (1); those without at are spread evenly. At most 12 in all." },
                                "color": ink_color_property("Its colour. Defaults to graphite."),
                                "route": enum_property(LinkRoute::ALL, LinkRoute::as_str, "How it runs: curved, elbow (straight runs at right angles) or straight. Defaults to curved."),
                                "start": enum_property(LinkHead::ALL, LinkHead::as_str, "What’s drawn where it starts: none, arrow (a filled head), open (an open head), dot or bar. Defaults to none."),
                                "end": enum_property(LinkHead::ALL, LinkHead::as_str, "What’s drawn where it ends, the same way. Defaults to arrow."),
                                "dashed": boolean_property("A dashed line. Defaults to false.")
                            },
                            "required": ["from", "to"]
                        }
                    },
                    "ink": {
                        "type": "array",
                        "description": "Ink marks to draw, in board coordinates as list_board gives them.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "kind": { "type": "string", "enum": crate::drawing::MARKS, "description": "circle goes around what around names; underline goes under what under names; rect is a box around what around names; arrow runs from from to to; text is words at x and y, or beside something; pen is a free stroke through points." },
                                "around": { "description": format!("For circle and rect: {TARGET}, or a list of them."), "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }] },
                                "under": { "description": format!("For underline: {TARGET}, or a list of them."), "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }] },
                                "from": { "description": format!("For arrow: where it starts, {TARGET}, or a point."), "anyOf": [{ "type": "string" }, point.clone()] },
                                "to": { "description": "For arrow: what it points at, given the same way.", "anyOf": [{ "type": "string" }, point.clone()] },
                                "text": { "type": "string", "description": "For text: the words." },
                                "x": number_property("For text: its left edge."),
                                "y": number_property("For text: its top edge."),
                                "beside": { "type": "string", "description": format!("For text instead of x and y: {TARGET}, to put the words to its right.") },
                                "points": { "type": "array", "items": point, "description": "For pen: the points it runs through, 2 to 2000." },
                                "color": ink_color_property("Its colour. Defaults to graphite."),
                                "size": number_property("How thick, 0.5 to 4. Defaults to 1.")
                            },
                            "required": ["kind"]
                        }
                    },
                    "at": {
                        "type": "object",
                        "description": "Where the drawing’s top left goes, in board coordinates as list_board gives them. Leave it out to put the drawing beside this session’s card.",
                        "properties": { "x": { "type": "number" }, "y": { "type": "number" } },
                        "required": ["x", "y"]
                    }
                }
            }
        }),
        json!({
            "name": "update_drawing",
            "description": "Changes what is on the board: a shape’s place, size, words, colour, kind or style, a link’s labels, colour, ends, route, heads or line, and where cards, notes and views are, which it only moves. Positions are board coordinates, as list_board gives them. Use it when the user asks for the board to be changed, rearranged or regrouped, or for something drawn on it to be fixed, and to fix what you drew; change the user’s own only when they ask. Ink isn’t changed: erase it and draw it again. Returns the ids it changed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "items": {
                        "type": "array",
                        "description": "Shapes to change, and cards, notes and views to move.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string", "description": "The id of a shape, card (its session id), note or view, from list_board." },
                                "x": number_property("Its new left edge."),
                                "y": number_property("Its new top edge."),
                                "w": number_property("A shape’s new width."),
                                "h": number_property("A shape’s new height."),
                                "text": { "type": "string", "description": "A shape’s new words." },
                                "color": ink_color_property("A shape’s new colour."),
                                "kind": enum_property(ShapeKind::BODIES, ShapeKind::as_str, "An outline’s new kind. Words on their own and pictures keep theirs."),
                                "fill": enum_property(ShapeFill::ALL, ShapeFill::as_str, "An outline’s new fill."),
                                "edge": enum_property(ShapeEdge::ALL, ShapeEdge::as_str, "An outline’s new edge."),
                                "text_size": enum_property(TextSize::ALL, TextSize::as_str, "A shape’s new size of words."),
                                "bold": boolean_property("Whether a shape’s words are bold.")
                            },
                            "required": ["id"]
                        }
                    },
                    "links": {
                        "type": "array",
                        "description": "Links to change.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string", "description": "A link’s id, from list_board or draw_on_board." },
                                "label": { "type": "string", "description": "Its first label’s new words, keeping any others. An empty string takes it off." },
                                "labels": { "type": "array", "items": label_items, "description": "All its labels, replacing the ones it has, given as in draw_on_board, after label when that’s given too. An empty list takes them all off." },
                                "color": ink_color_property("Its new colour."),
                                "from": { "type": "string", "description": format!("What it starts at now: {end}.") },
                                "to": { "type": "string", "description": "What it points at now, given the same way." },
                                "route": enum_property(LinkRoute::ALL, LinkRoute::as_str, "How it runs now."),
                                "start": enum_property(LinkHead::ALL, LinkHead::as_str, "What’s drawn where it starts now."),
                                "end": enum_property(LinkHead::ALL, LinkHead::as_str, "What’s drawn where it ends now."),
                                "dashed": boolean_property("Whether the line is dashed now.")
                            },
                            "required": ["id"]
                        }
                    }
                }
            }
        }),
        json!({
            "name": "erase_from_board",
            "description": "Takes shapes, links and ink off the board. A shape’s links go with it. Cards, notes and views can’t be erased. Use it when the user asks for something drawn on the board to go, and to take away what you drew once it’s no longer needed; erase the user’s own only when they ask. Returns what was erased, and what was skipped and why.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ids": { "type": "array", "items": { "type": "string" }, "description": "Ids of shapes, links and ink, from list_board, look_at_board or draw_on_board." }
                },
                "required": ["ids"]
            }
        }),
    ]
}

/// Every session's tool for changing what's on the board, after the
/// drawing tools (TOOL-122).
fn change_board_tool() -> Value {
    let colors: Vec<&str> = FolderColor::ALL.iter().map(|c| c.as_str()).collect();
    json!({
        "name": "change_board",
        "description": "Changes what is already on the user’s Nodus board, by the ids list_board gives: moves things, resizes them, lines them up, recolours notes, shapes, links and frames, restyles shapes, links and unlinks two things, glues things into a group or ungroups them, puts things in a frame, and takes things off the board (cards go to the archive, the rest is deleted). Give every change in one call, in order. The call is checked whole first: if any change can’t be made, nothing changes and the error says which. What you change glows on the board, and one ⌘Z takes back all you changed in a turn. Use it when the user asks for the board to be rearranged, tidied, recoloured, linked, grouped, framed or cleared; change the user’s own things only when they ask. Returns the ids it changed, archived and deleted.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "changes": {
                    "type": "array",
                    "description": "The changes, made in order, each on the board as the ones before left it.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "do": {
                                "type": "string",
                                "enum": DOES,
                                "description": "move: ids to x, y (the top left of the box round them) or by dx, dy, with what is glued to them and what frames hold. resize: each of ids to w by h. line_up: ids in the order given, in a row, a column or a grid (as), gap apart, from x, y or where they are. color: ids to color. restyle: shapes’ kind, fill, edge, text_size or bold. link: an arrow from from to to, with label. unlink: the links between from and to, or the links in ids. group: glues ids together. ungroup: takes apart the groups ids are in. frame: puts ids in the frame frame, which grows to hold them. remove: takes ids off the board: cards to the archive; notes, shapes, links, views, docs (their files stay) and frames (what they hold stays) deleted."
                            },
                            "ids": {
                                "type": "array",
                                "items": { "type": "string" },
                                "description": "What it changes: the ids of cards (their session ids), notes, views, shapes, docs, frames, rails or links from list_board, or \"self\" for your card."
                            },
                            "x": number_property("move: where their left edge goes; line_up: where the line starts. Board coordinates, as list_board gives them."),
                            "y": number_property("move: where their top edge goes; line_up: where the line starts."),
                            "dx": number_property("move: how far right instead (negative: left)."),
                            "dy": number_property("move: how far down instead (negative: up)."),
                            "w": number_property("resize: the new width."),
                            "h": number_property("resize: the new height."),
                            "as": { "type": "string", "enum": LINES, "description": "line_up: row (tops lined up), column (left edges lined up) or grid. Defaults to row." },
                            "gap": number_property("line_up: the space between them. Defaults to 32."),
                            "columns": { "type": "integer", "minimum": 1, "description": "line_up as a grid: how many across. Defaults to the square root of how many there are, rounded up." },
                            "color": { "type": "string", "enum": colors, "description": "color: the colour. Shapes and links come in graphite, red, orange, green, blue and purple; notes and frames in those, pink and yellow. link: the arrow’s colour." },
                            "kind": enum_property(ShapeKind::BODIES, ShapeKind::as_str, "restyle: an outline’s new kind."),
                            "fill": enum_property(ShapeFill::ALL, ShapeFill::as_str, "restyle: an outline’s new fill."),
                            "edge": enum_property(ShapeEdge::ALL, ShapeEdge::as_str, "restyle: an outline’s new edge."),
                            "text_size": enum_property(TextSize::ALL, TextSize::as_str, "restyle: how big its words are."),
                            "bold": boolean_property("restyle: whether its words are bold."),
                            "from": { "type": "string", "description": "link, unlink: what the arrow starts at, an id from list_board or \"self\"." },
                            "to": { "type": "string", "description": "link, unlink: what it points at, given the same way." },
                            "label": { "type": "string", "description": "link: a few words on the arrow." },
                            "frame": { "type": "string", "description": "frame: the frame’s id from list_board." }
                        },
                        "required": ["do"]
                    }
                }
            },
            "required": ["changes"]
        }
    })
}

/// Every session's frame tool, after the drawing tools (TOOL-116, FRAME-041).
fn frame_tool() -> Value {
    json!({
        "name": "create_frame",
        "description": "Puts a frame on the user’s Nodus board: a named, tinted box whose contents (what has its centre in it) move with it. Give around to frame things already there, by their ids from list_board: cards, notes, views, shapes, docs or frames; what is glued to them comes too. If the box round them would take in anything else, they’re moved together to a free spot first, as the user’s Put in a frame does. Without around it’s an empty frame, w by h, beside your card unless at puts it at a point or inside another frame. Use it when the user asks for things framed, or for a frame to fill, such as one per idea. Returns the frame’s id and box, what it holds and what was moved.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "The frame’s name, shown in its header: a few words for what it holds, such as Checkout ideas." },
                "around": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "What to frame: the ids of cards (their session ids), notes, views, shapes, docs and frames from list_board, or \"self\" for this session’s card. Rails, links and ink can’t go in a frame."
                },
                "at": {
                    "description": "For an empty frame: where its top left goes, {\"x\": …, \"y\": …} in board coordinates as list_board gives them, or a frame’s id from list_board to put it inside that frame, which grows to hold it. Leave it out to put the frame beside this session’s card.",
                    "anyOf": [
                        {
                            "type": "object",
                            "properties": { "x": { "type": "number" }, "y": { "type": "number" } },
                            "required": ["x", "y"]
                        },
                        { "type": "string" }
                    ]
                },
                "w": number_property("An empty frame’s width. Defaults to 768, room for a session’s card."),
                "h": number_property("An empty frame’s height. Defaults to 818."),
                "color": color_property("The frame’s tint. Defaults to a colour no other frame has yet.")
            },
            "required": ["name"]
        }
    })
}

/// Every session's tool for making a rail, after create_frame (RAIL-151).
fn create_rail_tool() -> Value {
    json!({
        "name": "create_rail",
        "description": "Puts a new rail on the user’s Nodus board: a work queue whose tickets are each done by a fresh Claude Code session in its own worktree, which opens a pull request. Give it a name no other rail on the board has, and say in job what it does with each ticket. after lists the rails its arrows lead to: a finished ticket goes on along them, moved or copied. checks are the commands Nodus runs before a ticket on it is done. It goes beside your card unless at puts it near a point or inside a frame. Use it when the user asks for a rail, such as one for an idea or a stage of the work; then add_tickets puts work on it. Returns the rail as list_rails gives it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "The rail’s name, shown in its header: a word or two for what it does, such as Review. No other rail on the board may have it." },
                "job": { "type": "string", "description": "What it does with each ticket, such as: review the pull request, fix what you find, and approve it. Each ticket’s session reads it first. Leave it out and they just do the ticket." },
                "processor": {
                    "type": "string",
                    "enum": ["fresh", "session", "none"],
                    "description": "What works its tickets: fresh, a fresh session for each (the default); session, one session that takes them in turn; none, no session, so tickets pass straight on along its arrows."
                },
                "pace": { "type": "integer", "minimum": 1, "maximum": 8, "description": "How many of its tickets run at once, 1 to 8. Defaults to 2." },
                "brain": boolean_property("true gives it a brain: a Claude session that plans its tickets, setting what waits for what, splitting big ones, setting the pace and retrying failures. Defaults to false, a simple rail that only follows its rules."),
                "checks": {
                    "type": "object",
                    "description": "What Nodus runs itself in each ticket’s worktree before the ticket counts as done; a command that fails sends the ticket back to its session. Give them for a rail whose tickets change code, taken from how the project checks its work (its CLAUDE.md, CI workflows, package scripts). Leave it out for a rail that reviews, triages or writes notes.",
                    "properties": {
                        "before": { "type": "string", "description": "One shell line that sets the worktree up first, such as npm ci. Leave it out when nothing’s needed." },
                        "commands": { "type": "array", "items": { "type": "string" }, "description": "Shell lines, in the order they run, such as the project’s format, lint and test commands as it really runs them; never a watch mode or anything that waits for input. At most 20." }
                    }
                },
                "after": {
                    "type": "array",
                    "description": "The rails its arrows lead to, from list_rails. transfer is move (the ticket itself goes on, the default) or copy (a copy goes on and the ticket stays done here). A ticket can’t be in two places, so one sent along two arrows that move is copied along both.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "rail": { "type": "string", "description": "The rail’s name or id." },
                            "transfer": { "type": "string", "enum": ["move", "copy"] }
                        },
                        "required": ["rail"]
                    }
                },
                "at": {
                    "description": "Where it goes: {\"x\": …, \"y\": …} in board coordinates as list_board gives them (the nearest free spot to it), or a frame’s id from list_board to put it inside that frame, which grows to hold it. Leave it out to put it beside this session’s card.",
                    "anyOf": [
                        {
                            "type": "object",
                            "properties": { "x": { "type": "number" }, "y": { "type": "number" } },
                            "required": ["x", "y"]
                        },
                        { "type": "string" }
                    ]
                }
            },
            "required": ["name"]
        }
    })
}

/// Every session's tool for starting another session on the board, after
/// create_rail (TOOL-117).
fn create_session_tool() -> Value {
    let models: Vec<&str> = SessionModel::ALL.iter().map(|m| m.as_str()).collect();
    json!({
        "name": "create_session",
        "description": "Starts another Claude Code session on the user’s Nodus board, as a card beside yours that runs prompt, its first message, in this project’s folder. It has none of your context, so the prompt is its whole brief: what to achieve, which files or areas matter, what not to touch and how to check its work. It runs in your permission mode, on your model unless model says otherwise, and the user can open it, answer it and stop it. Use it, not a subagent, when the user asks for another session or a helper for a separate piece of work; it costs the user tokens, so never start one unasked. It works on its own: you won’t hear from it, so don’t wait for it. A session another session started can start only a few more. Returns the new session’s id.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "prompt": { "type": "string", "description": "Its first message: the whole brief, since it has none of your context." },
                "title": { "type": "string", "description": "Its card’s title, a few words. Leave it out and Claude Code names it from the prompt." },
                "model": { "type": "string", "enum": models, "description": "The model it runs on. Leave it out to use yours." },
                "at": {
                    "description": "Where its card goes: {\"x\": …, \"y\": …} in board coordinates as list_board gives them (the nearest free spot to it), or a frame’s id from list_board to put it inside that frame, which grows to hold it. Leave it out to put it beside your card.",
                    "anyOf": [
                        {
                            "type": "object",
                            "properties": { "x": { "type": "number" }, "y": { "type": "number" } },
                            "required": ["x", "y"]
                        },
                        { "type": "string" }
                    ]
                }
            },
            "required": ["prompt"]
        }
    })
}

/// Every session's tool for making one ticket, on a rail or loose on the
/// board, after create_session (RAIL-152).
fn create_ticket_tool() -> Value {
    json!({
        "name": "create_ticket",
        "description": "Puts one ticket on the user’s Nodus board: a piece of work that a fresh Claude Code session does in its own worktree, opening a pull request. Give rail to put it in that rail’s queue, where it runs in its turn. Leave rail out and it sits loose on the board, beside your card unless at puts it near a point or inside a frame; a loose ticket doesn’t run until the user starts it with its ▶ or drops it on a rail. Use it when the user asks for a ticket, such as one to note down a bug or an idea; for several on one rail, use add_tickets. Its brief must stand on its own, and done_when says how to check it. Returns the ticket’s id and number, and its rail or its place on the board.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "title": { "type": "string", "description": "3 to 8 words that say what gets done." },
                "brief": { "type": "string", "description": "What to do and why, the files or areas involved, and what not to touch. The session that does it reads only this." },
                "done_when": { "type": "array", "items": { "type": "string" }, "description": "Checks the session can run or see for itself, such as a test that passes." },
                "needs": { "type": "array", "items": { "type": "string" }, "description": "What it waits for: tickets on the board, as T-41." },
                "links": { "type": "array", "items": { "type": "string" }, "description": "Spec IDs and file paths it’s about." },
                "rail": { "type": "string", "description": "The rail to put it on, by its name or id from list_rails. Leave it out for a loose ticket on the board." },
                "at": {
                    "description": "Where a loose ticket goes: {\"x\": …, \"y\": …} in board coordinates as list_board gives them (the nearest free spot to it), or a frame’s id from list_board to put it inside that frame, which grows to hold it. Leave it out to put it beside your card. Not for a ticket on a rail.",
                    "anyOf": [
                        {
                            "type": "object",
                            "properties": { "x": { "type": "number" }, "y": { "type": "number" } },
                            "required": ["x", "y"]
                        },
                        { "type": "string" }
                    ]
                }
            },
            "required": ["title", "brief"]
        }
    })
}

/// Every session's tool for making a button, after create_ticket (31
/// BTN-050).
fn create_button_tool() -> Value {
    json!({
        "name": "create_button",
        "description": "Puts a button on the user’s Nodus board: a pill that runs a prompt in a new session each time the user presses it. Its name, icon and prompt are drafted from description, and words there that say when, such as every weekday at 9, make it run on that schedule too. It goes beside your card unless at says where. Use it when the user asks for a button. Returns its id, name, prompt, place and schedule.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "description": { "type": "string", "description": "What pressing it does, in a sentence, and when it runs by itself if it should." },
                "at": {
                    "description": "Where it goes: {\"x\": …, \"y\": …} in board coordinates as list_board gives them (the nearest free spot to it), or a frame’s id from list_board to put it inside that frame, which grows to hold it. Leave it out to put it beside your card.",
                    "anyOf": [
                        {
                            "type": "object",
                            "properties": { "x": { "type": "number" }, "y": { "type": "number" } },
                            "required": ["x", "y"]
                        },
                        { "type": "string" }
                    ]
                }
            },
            "required": ["description"]
        }
    })
}

/// What a view's page, data, commands and refresh look like, for create_view
/// and update_view (`VIEW_PROPERTIES`), in order.
fn view_properties() -> Vec<(&'static str, Value)> {
    vec![
        (
            "title",
            json!({ "type": "string", "description": "A short name for the view, shown on its card." }),
        ),
        (
            "html",
            json!({
                "type": "string",
                "description": "The page: one self-contained HTML document, with its CSS and JavaScript inline. It draws from nodus.data."
            }),
        ),
        (
            "data",
            json!({
                "description": "JSON the page draws from, as nodus.data. Sending new data updates the page in place without reloading it."
            }),
        ),
        (
            "commands",
            json!({
                "type": "array",
                "description": "Shell commands the page may run, replacing the ones it had. The user allows each command line once on the card; an unchanged one stays allowed.",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "What the page calls it by: nodus.run(name)." },
                        "run": { "type": "string", "description": "The command line, run in the project folder with the user’s shell environment." },
                        "every": { "type": "number", "description": "Minutes between runs while the app is open (at least 1). Leave out to run only when the page asks." }
                    },
                    "required": ["name", "run"]
                }
            }),
        ),
        (
            "refresh",
            json!({
                "type": ["object", "null"],
                "description": "Asks the view’s brain to bring it up to date every so often, for data only Claude can fetch (an MCP server, say). Each refresh costs tokens. null stops it.",
                "properties": {
                    "every": { "type": "number", "description": "Minutes between refreshes, at least 10." },
                    "prompt": {
                        "type": "string",
                        "description": "What the brain is asked each time. It starts fresh, so say where the data comes from and to send it with update_view."
                    }
                },
                "required": ["every", "prompt"]
            }),
        ),
        (
            "start_sessions",
            json!({
                "type": "boolean",
                "description": "Lets the page start Claude sessions on the board with nodus.startSession, from buttons the user clicks. Only turn it on when the user asks for the view to start sessions."
            }),
        ),
        (
            "background",
            json!({
                "type": "boolean",
                "description": "false takes away the board’s panel, the rounded card behind the page, so the page sits straight on the board, transparent where it draws nothing, and draws its own surface: a sticky note, a sticker, one big number. Leave it out for tables, dashboards and forms, which suit the panel. true puts the panel back."
            }),
        ),
        (
            "ticket_tray",
            json!({
                "type": "boolean",
                "description": "false: the page draws the view’s tickets itself and lets the user drag each out with nodus.tickets.drag. Leave it out for the board’s tray of ticket chips under the page."
            }),
        ),
        (
            "accepts_tickets",
            json!({
                "type": "boolean",
                "description": "true lets the user drop tickets from the board onto the view, which then holds them (nodus.tickets), and you hear about them in view reports. For a view that sends work somewhere, such as one that files tickets as Linear issues."
            }),
        ),
        (
            "tickets",
            json!({
                "type": "array",
                "description": "The tickets the view holds, by key, as nodus.tickets.sync sets them: each { key, title, brief, done_when, links, url }, key being your own id for it, such as ENG-123. New keys are added, held ones with the same key updated, and held ones whose key isn’t here removed; one the user has already dragged out is left alone. [] removes them all. Leave it out to keep them as they are.",
                "items": {
                    "type": "object",
                    "properties": {
                        "key": { "type": "string" },
                        "title": { "type": "string" },
                        "brief": { "type": "string" },
                        "done_when": { "type": "array", "items": { "type": "string" } },
                        "links": { "type": "array", "items": { "type": "string" } },
                        "url": { "type": "string" }
                    },
                    "required": ["key", "title"]
                }
            }),
        ),
        (
            "width",
            json!({ "type": "number", "description": "Card width in board units. Defaults to 480." }),
        ),
        (
            "height",
            json!({ "type": "number", "description": "Card height in board units. Defaults to 360." }),
        ),
    ]
}

fn view_id_property() -> (&'static str, Value) {
    (
        "view_id",
        json!({
            "type": "string",
            "description": "An id from create_view or list_views. A view’s brain can leave it out for its own view."
        }),
    )
}

fn properties(entries: Vec<(&'static str, Value)>) -> Value {
    Value::Object(entries.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// Every session's view tools (`VIEW_TOOLS`). How to write a page is the
/// `nodus:views` skill's (VIEW-160), so `create_view` says how to hand a
/// view to its brain instead (VIEW-161).
fn view_tools() -> Vec<Value> {
    let mut create = view_properties();
    for (name, property) in &mut create {
        if *name == "html" {
            *property = json!({
                "type": "string",
                "description": "The page, when you write it yourself: one self-contained HTML document, with its CSS and JavaScript inline. It draws from nodus.data. Leave it out to have the view’s brain build it."
            });
        }
    }
    create.push((
        "description",
        json!({
            "type": "string",
            "description": "The brain’s brief, which it goes on without this conversation: what the view shows and what for, where its data comes from, how fresh it should be, and what the user asked for. Needed without html."
        }),
    ));
    let mut update = vec![view_id_property()];
    update.extend(view_properties());
    vec![
        json!({
            "name": "create_view",
            "description": CREATE_VIEW,
            "inputSchema": { "type": "object", "properties": properties(create), "required": ["title"] }
        }),
        json!({
            "name": "update_view",
            "description": "Changes a view on the board: its page, its data, its title, its commands or its refresh schedule. Leave out what stays the same. To show fresh data, send only data. Before changing a page’s html, use the nodus:views skill, which has how a page works and the board’s look. Returns the commands waiting for the user to allow them and, when the page changed, any JavaScript errors it hit as it loaded.",
            "inputSchema": { "type": "object", "properties": properties(update) }
        }),
        json!({
            "name": "get_view",
            "description": "Reads a view as it is now: its page, data and saved state, its commands with whether the user allowed them and their last output, its refresh schedule, and the JavaScript errors it hit lately.",
            "inputSchema": { "type": "object", "properties": properties(vec![view_id_property()]) }
        }),
        json!({
            "name": "list_views",
            "description": "Lists the views on the board: each one’s id, title and description, and whether it’s yours.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
    ]
}

/// The tools that show something in the session's chat (TOOLCHAT-001…003).
fn chat_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "show_visual",
            "description": VISUAL_GUIDE,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "visual": { "type": "object", "description": "A chart (an object with \"mark\") or a layout (an object with \"rows\"), as described above." }
                },
                "required": ["visual"]
            }
        }),
        json!({
            "name": "ask",
            "description": ASK_GUIDE,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "A short, specific name for what this asks, such as \"Settings redesign: layout\"." },
                    "submit": { "type": "string", "description": "The send button's label. Defaults to Send answers." },
                    "questions": {
                        "type": "array",
                        "description": "1 to 20 questions, in the order the user should answer them.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "tag": { "type": "string", "description": "A short label to refer to it by, such as Q1." },
                                "title": { "type": "string", "description": "The question." },
                                "detail": { "type": "string", "description": "Why it matters, in a sentence or two." },
                                "name": { "type": "string", "description": "The answer's key. Defaults to the title." },
                                "multiple": { "type": "boolean", "description": "The user may pick several choices." },
                                "type": { "type": "string", "enum": ["text"], "description": "A text box instead of choices." },
                                "placeholder": { "type": "string", "description": "The text box's hint." },
                                "choices": {
                                    "type": "array",
                                    "description": "2 to 26 choices: each its label, or { label, detail, value, recommended }.",
                                    "items": {}
                                }
                            },
                            "required": ["title"]
                        }
                    }
                },
                "required": ["title", "questions"]
            }
        }),
        json!({
            "name": "show_page",
            "description": PAGE_GUIDE,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "A short, specific name for the page." },
                    "html": { "type": "string", "description": "A whole, self-contained HTML page, as for create_view." },
                    "description": { "type": "string", "description": "What the page is for." },
                    "data": { "description": "JSON the page reads as nodus.data." },
                    "width": { "type": "number", "description": "Width in px; defaults to 480." },
                    "height": { "type": "number", "description": "Height in px; defaults to 330." },
                    "background": { "type": "boolean", "description": "false: no panel behind the page, which sits straight on the board and draws its own surface, as for create_view." }
                },
                "required": ["title", "html"]
            }
        }),
    ]
}

/// `show_visual`'s description: what it's for and the JSON it takes.
const VISUAL_GUIDE: &str = "Shows a chart, stat tiles, a table or a text layout in the user's chat, drawn natively under your reply. Prefer it to describing numbers in prose, and to ASCII tables. It returns an error naming the problem when the JSON doesn't fit; fix it and call again.\n\nThe visual is one of:\n- A chart: a Vega-Lite subset. \"mark\": bar, line, area, point (circle, square) or arc (pie; {\"type\": \"arc\", \"innerRadius\": 50} for a donut); the object form {\"type\": \"line\", \"point\": true} adds points. \"data\": {\"values\": [rows]} inline only. \"encoding\" channels: x, y, color, theta, tooltip, xOffset (grouped bars). Field definitions: field, type (quantitative, nominal, ordinal, temporal), aggregate (sum, mean, count, min, max, median), title, sort (\"ascending\", \"descending\", null, or an array of values), axis (null, or {\"title\"}), scale ({\"domain\": [min, max], \"zero\": false}), stack (null, true, \"normalize\"). Optional \"title\" and \"height\" (100 to 600). Bars that share an x stack by color unless xOffset groups them. Not supported: layer, facet, repeat, concat, transform, params, bin, data.url and the rule, text, tick and rect marks; compute bins, totals or averages into the rows yourself.\n- A layout: {\"title\"?, \"rows\": [part, …]}, top to bottom, where a part is {\"chart\": chart}, {\"stats\": [{\"label\", \"value\", \"note\"?, \"tone\"?: \"good\" | \"bad\" | \"neutral\"}]}, {\"table\": {\"columns\"?, \"rows\": [[…]] or [{…}]}}, {\"text\": markdown} or {\"columns\": [part, …]} side by side. Any part may have a \"title\".\n\nThe width always fits the chat. Aggregate large data before sending it.";

/// `ask`'s description.
const ASK_GUIDE: &str = "Asks the user questions as a form in their chat: every question at once, choices picked with a click (lettered for them, with an \"Other\" choice and a note box added), and one Send button. Use it instead of asking in prose or with AskUserQuestion when you need the user's decisions. Give the form a short, specific title, and each choice question 2 or more choices; mark the one you recommend with \"recommended\": true, and link what a question is about (a PR, a file) in its title or detail. After calling it, end your turn: the answers arrive as the user's next message, in a <nodus-answers> block keyed by question (its name, else its title). A question left blank arrives as \"skipped\", a note as \"<key> (note)\".";

/// `create_view`'s description (VIEW-161).
const CREATE_VIEW: &str = "Puts a view on the user’s Nodus board, beside this session’s card: a small live web page, such as a table, a dashboard or a chart, that stays up to date. Use it when the user asks for a view or for custom UI on the board.\n\nA view has a brain, a Claude session of its own that builds its page and keeps it up to date. Hand the building to it: give a title and a description, and leave out html. The brain starts at once without this conversation, so the description is its whole brief: what the view shows and what for, where the data comes from (commands you know work and what their output looks like, MCP tools, files, the env vars that hold tokens), how fresh it should be, and what the user asked about its look or what it does. Pass data you already have as data. It returns straight away with the view’s id and the commands waiting for the user to allow them: tell the user the view is on its way, and don’t wait for it.\n\nWrite the html yourself only for a small page whose content you already have, and use the nodus:views skill first: it has how a page works, the board’s look and examples. Then it also returns any JavaScript errors the page hit as it loaded; fix them.";

/// `show_page`'s description.
const PAGE_GUIDE: &str = "Puts a page on the user's Nodus board beside this session's card, and a card for it in their chat: for what show_visual and ask can't express, such as a UI mockup, layouts compared side by side, or a small interactive tool. You write the page: use the nodus:views skill first, for how a page works, the board's look and examples. It's one self-contained HTML page with no network, styled with the board's --nodus-* CSS variables. A page that asks the user something calls nodus.submit(answers) (any JSON) from its own Send button; the answers arrive as the user's next message, in a <nodus-answers> block. Returns the view's id; change the page with update_view.";

/// GOAL-023: a goal's session's tools, on top of an ordinary session's.
fn goal_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "goal_update",
            "description": "Reports how the goal you are pursuing is going, for its tile on the user's Nodus board. Call it before each check-in ends. Give what you have: the number now (value) or the steps (each with done), a journal line on what you learned or did (concrete: numbers, links), a phase in a few words, and when to check in next in words (\"in 7 days\", \"tomorrow at 9\", \"monday\"). At the first check-in, also give a short title and the metric: its name, unit, start and target. The board shows how far along it is from the start to the target. Returns that, and when it checks in next.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "A few words for the goal, for its tile." },
                    "metric": {
                        "type": "object",
                        "description": "The number the goal moves. Give it at the first check-in, or when it changes.",
                        "properties": {
                            "name": { "type": "string", "description": "What's measured, such as Signup conversion." },
                            "unit": { "type": "string", "description": "Such as %, ms or users." },
                            "start": { "type": "number", "description": "Where it was when the goal began." },
                            "target": { "type": "number", "description": "Where the goal wants it." }
                        }
                    },
                    "value": { "type": "number", "description": "Where the number stands now." },
                    "steps": {
                        "type": "array",
                        "description": "For a goal without a number: the steps to it, each done or not. Replaces the list.",
                        "items": {
                            "type": "object",
                            "properties": { "text": { "type": "string" }, "done": { "type": "boolean" } },
                            "required": ["text"]
                        }
                    },
                    "progress": { "type": "number", "description": "How far along it is, 0 to 100, when neither a number nor steps says." },
                    "phase": { "type": "string", "description": "What you're doing now, in a few words, such as Judging experiment 2." },
                    "journal": { "type": "string", "description": "One line on what you learned or did this check-in." },
                    "next_check_in": { "type": "string", "description": "When to check in next, in words. Leave long enough for a change to show." }
                }
            }
        }),
        json!({
            "name": "goal_finish",
            "description": "Ends the goal you are pursuing: reached, or given up because it can't be reached. It stops checking in. Say why in reason.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "reached": { "type": "boolean", "description": "true when the goal is reached; false to give it up." },
                    "reason": { "type": "string", "description": "Why, in a line, with the numbers." }
                },
                "required": ["reached", "reason"]
            }
        }),
    ]
}

/// An action run's tools, on top of the common ones (`SESSION_TOOLS`).
fn session_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "list_sessions",
            "description": "Lists the sessions on this project’s Nodus board. Each has its id, title, kind (claude or terminal), status (working, waiting for the user, or done), whether its process is running, whether it is archived, the section it is in, Claude’s last reply, and when it was last active. The session running this action is not listed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "include_archived": { "type": "boolean", "description": "Also list archived sessions. Defaults to false." }
                }
            }
        }),
        json!({
            "name": "archive_sessions",
            "description": "Moves sessions into the board’s archive and stops their processes. Their transcripts are kept, so they can be picked up again later. A session nothing was said in is removed from the board instead, as there is nothing to keep. Sessions that are working or waiting for the user are skipped unless force is true. Terminals cannot be archived.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_ids": { "type": "array", "items": { "type": "string" }, "description": "Ids from list_sessions." },
                    "force": { "type": "boolean", "description": "Archive sessions even if they are working or waiting." }
                },
                "required": ["session_ids"]
            }
        }),
    ]
}

/// The board coordinator's own tools (COORD-032), after the action run's.
fn coordinator_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "start_session",
            "description": "Starts a Claude Code session for one piece of work. It runs inside you, off the board (the user can show it there), in auto mode, and reports to you when its turn ends. It has none of your context, so the prompt is its whole brief: what to achieve, which files or areas matter, what not to touch, and how to check its work. Returns its session id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "A few words for it, shown as its title." },
                    "prompt": { "type": "string", "description": "Its brief, sent as its first message." }
                },
                "required": ["title", "prompt"]
            }
        }),
        json!({
            "name": "message_session",
            "description": "Sends one of your members a message, marked as coming from you: typed in at once if it’s idle, or queued until its turn ends if it’s working or waiting for the user. Use it to steer it, answer it, or tell it to go ahead. Returns whether it was queued.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string", "description": "A member’s id, from list_sessions or a board report." },
                    "text": { "type": "string", "description": "The message." }
                },
                "required": ["session_id", "text"]
            }
        }),
    ]
}

/// Every session's rail tools (RAIL-131, RAIL-132, RAIL-150, RAIL-171).
fn rail_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "list_rails",
            "description": "Lists the rails on this session’s Nodus board, with their checks and tickets. A rail is a work queue: a fresh Claude Code session does each ticket on it, in its own worktree, and opens a pull request. A ticket waits for the tickets in its needs, and the rails' arrows send finished tickets on to the next rail.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "add_tickets",
            "description": "Puts tickets on a rail on this session’s Nodus board. Each ticket is done in turn by a fresh Claude Code session in its own worktree, which opens a pull request, so each should be one pull request’s worth, with a brief that stands on its own. Use it when the user asks you to put work on a rail, such as the delivery slices of a plan. Say how to check each in done_when, and what it waits for in needs: tickets on the board (as T-41) or ones earlier in this call (by their key). Returns each ticket’s id and number.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "rail": { "type": "string", "description": "The rail’s id or name, from list_rails. Leave out when the board has one rail." },
                    "tickets": {
                        "type": "array",
                        "description": "The tickets, in the order they should run. At most 50.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "key": { "type": "string", "description": "A name for it in this call, for later tickets’ needs." },
                                "title": { "type": "string", "description": "3 to 8 words that say what gets done." },
                                "brief": { "type": "string", "description": "What to do and why, the files or areas involved, and what not to touch. The session that does it reads only this." },
                                "done_when": { "type": "array", "items": { "type": "string" }, "description": "Checks the session can run or see for itself, such as a test that passes." },
                                "needs": { "type": "array", "items": { "type": "string" }, "description": "What it waits for: tickets on the board, as T-41, or keys of earlier ones in this call." },
                                "links": { "type": "array", "items": { "type": "string" }, "description": "Spec IDs and file paths it’s about." }
                            },
                            "required": ["title", "brief"]
                        }
                    }
                },
                "required": ["tickets"]
            }
        }),
        json!({
            "name": "delete_ticket",
            "description": "Takes a ticket off a rail on this session’s Nodus board, at once and for good: a duplicate, one that’s no longer needed, or one added by mistake. A session working on it is stopped and goes to the archive, and tickets that waited for it no longer do. Not for the ticket you’re working on: report on that one instead.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "rail": { "type": "string", "description": "The rail’s id or name, from list_rails. Leave out when the board has one rail." },
                    "ticket": { "type": "string", "description": "The ticket on that rail, as T-41, by its id, or by its title." }
                },
                "required": ["ticket"]
            }
        }),
        json!({
            "name": "mark_ticket_done",
            "description": "Marks a ticket on a rail on this session’s Nodus board done, as its Mark done does, with your report: a two- or three-sentence summary of what was done, and the pull requests’ URLs. A session working on it is stopped first. Then its rail’s arrows send it on to the next rails; send_to picks which of them it goes to, and [] keeps it done on this rail. Use it when the user asks for a ticket to be marked done, such as one whose work was finished after its try ended. Not for the ticket you’re working on: report on that one with finish_ticket.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "rail": { "type": "string", "description": "The rail’s id or name, from list_rails. Leave out when the board has one rail." },
                    "ticket": { "type": "string", "description": "The ticket on that rail, as T-41, by its id, or by its title." },
                    "summary": { "type": "string", "description": "Two or three sentences on what was done and checked." },
                    "pull_requests": { "type": "array", "items": { "type": "string" }, "description": "The pull requests’ URLs." },
                    "send_to": { "type": "array", "items": { "type": "string" }, "description": "The rails this ticket goes on to, by name, from those its rail's arrows lead to (list_rails gives them as after). [] keeps it done on this rail. Leave it out to send it along every arrow." }
                },
                "required": ["ticket", "summary"]
            }
        }),
    ]
}

/// Every session's doc tools (DOC-130, DOC-132).
fn doc_tools() -> Vec<Value> {
    let path = "The markdown file, relative to the project’s folder, such as docs/work/billing/spec.md.";
    vec![
        json!({
            "name": "create_doc",
            "description": "Writes a markdown file in this project, not committed, and puts it on the user's Nodus board as a doc card beside your card. There the user reads it, edits it, comments on it and asks its own Claude about it. Use it for a doc the user should read and shape, such as a spec or a plan written from an intent. path is relative to the project's folder. A file that's already there is replaced only with replace: true. If the file is on the board already, the board shows its card instead of adding another.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": path },
                    "markdown": { "type": "string", "description": "The doc’s whole text, in Markdown." },
                    "replace": boolean_property("true to write over a file that’s already there. Defaults to false.")
                },
                "required": ["path", "markdown"]
            }
        }),
        json!({
            "name": "open_doc",
            "description": "Puts a markdown file from this project on the user's Nodus board as a doc card beside your card, where the user can read, edit and comment on it, or shows its card if it's there already. path is relative to the project's folder.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string", "description": path } },
                "required": ["path"]
            }
        }),
    ]
}

/// A ticket's session's own tool (RAIL-133).
fn ticket_tools() -> Vec<Value> {
    vec![json!({
        "name": "finish_ticket",
        "description": "Reports on the ticket you're working on, at the end of your work: done (true when every \"done when\" check passes), a two- or three-sentence summary of what you did and checked, the pull request's URL, and how each \"done when\" line went. When it's done, its rail's arrows send it on to the next rails; send_to picks which of them it goes to, and [] keeps it done on this rail. Call it once, last, then end your turn.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "done": { "type": "boolean", "description": "true when every \"done when\" check passes." },
                "summary": { "type": "string", "description": "Two or three sentences on what you did and checked, or what’s in the way." },
                "pull_requests": { "type": "array", "items": { "type": "string" }, "description": "The pull requests’ URLs." },
                "send_to": { "type": "array", "items": { "type": "string" }, "description": "The rails this ticket goes on to, by name, from those its rail's arrows lead to (list_rails gives them as after). [] keeps it done on this rail. Leave it out to send it along every arrow." },
                "checks": {
                    "type": "array",
                    "description": "How each \"done when\" check went.",
                    "items": {
                        "type": "object",
                        "properties": { "check": { "type": "string" }, "passed": { "type": "boolean" } },
                        "required": ["check", "passed"]
                    }
                }
            },
            "required": ["done", "summary"]
        }
    })]
}

/// A rail's brain's own tools (RAIL-134).
fn brain_tools() -> Vec<Value> {
    let ticket = json!({ "type": "string", "description": "A ticket on your rail, as T-41 or by its id." });
    let tickets = json!({ "type": "array", "items": { "type": "string" }, "description": "Tickets on your rail, as T-41 or by their ids." });
    vec![
        json!({
            "name": "set_needs",
            "description": "Sets what a ticket on your rail waits for, so it doesn't change the same code as another at the same time, and lets it through once those are done. It replaces the needs you set for it before; the ones the user set stay. Say why in reason, in one line.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticket": ticket,
                    "needs": tickets,
                    "reason": { "type": "string", "description": "Why it waits, in one line." }
                },
                "required": ["ticket", "needs", "reason"]
            }
        }),
        json!({
            "name": "split_ticket",
            "description": "Splits a ticket on your rail that hasn't started into 2 to 8 parts that each make one pull request. The parts take its place, wait for what it waited for and for their own needs, and are let through; tickets that waited for it wait for every part. Returns each part's id and number.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticket": ticket,
                    "into": {
                        "type": "array",
                        "description": "The parts, in the order they should run.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "key": { "type": "string", "description": "A name for it in this call, for later parts' needs." },
                                "title": { "type": "string", "description": "3 to 8 words that say what gets done." },
                                "brief": { "type": "string", "description": "What to do and why, the files or areas involved, and what not to touch. The session that does it reads only this." },
                                "done_when": { "type": "array", "items": { "type": "string" }, "description": "Checks the session can run or see for itself." },
                                "needs": { "type": "array", "items": { "type": "string" }, "description": "Earlier parts it waits for, by key, or tickets on your rail, as T-41." }
                            },
                            "required": ["title", "brief"]
                        }
                    }
                },
                "required": ["ticket", "into"]
            }
        }),
        json!({
            "name": "let_through",
            "description": "Lets tickets on your rail through as they are: each starts once what it waits for is done and the pace leaves room.",
            "inputSchema": {
                "type": "object",
                "properties": { "tickets": tickets },
                "required": ["tickets"]
            }
        }),
        json!({
            "name": "set_pace",
            "description": "Sets how many of your rail's tickets run at once, from 1 to 8: fewer when they touch the same areas, more when they're far apart.",
            "inputSchema": {
                "type": "object",
                "properties": { "pace": { "type": "integer", "minimum": 1, "maximum": 8 } },
                "required": ["pace"]
            }
        }),
        json!({
            "name": "retry_ticket",
            "description": "Gives a ticket on your rail that failed its first try a second one, in the same session, with your note on what to do differently. A ticket that has had two tries is the user's.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticket": ticket,
                    "note": { "type": "string", "description": "What to do differently this time." }
                },
                "required": ["ticket", "note"]
            }
        }),
    ]
}

/// A doc's Claude's own tool (DOC-115).
fn doc_claude_tools() -> Vec<Value> {
    vec![json!({
        "name": "reply_to_comment",
        "description": "Replies in a comment thread on the doc you look after, on the user's Nodus board. Use it to answer a comment that mentions @Claude; Nodus sends you the thread and its id. Keep it short: what you found, or what you changed in the doc.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "comment_id": { "type": "string", "description": "The thread’s id, from Nodus’s message." },
                "text": { "type": "string", "description": "Your reply, in plain words." }
            },
            "required": ["comment_id", "text"]
        }
    })]
}

/// The `tools/list` answers: an ordinary session's tools, an action run's,
/// a goal's session's, the board coordinator's, a ticket's session's, a
/// rail's brain's and a doc's Claude's.
#[derive(Debug, Clone)]
pub(crate) struct ToolLists {
    pub(crate) session: Value,
    pub(crate) run: Value,
    pub(crate) goal: Value,
    pub(crate) coordinator: Value,
    pub(crate) ticket: Value,
    pub(crate) brain: Value,
    pub(crate) doc_claude: Value,
}

impl ToolLists {
    pub(crate) fn new() -> Self {
        let mut session = common_tools();
        session.extend(drawing_tools());
        session.push(change_board_tool());
        session.push(frame_tool());
        session.push(create_rail_tool());
        session.push(create_session_tool());
        session.push(create_ticket_tool());
        session.push(create_button_tool());
        session.extend(rail_tools());
        session.extend(doc_tools());
        session.extend(view_tools());
        session.extend(chat_tools());
        let mut run = session.clone();
        run.extend(session_tools());
        let mut goal = session.clone();
        goal.extend(goal_tools());
        let mut coordinator = run.clone();
        coordinator.extend(coordinator_tools());
        let mut ticket = session.clone();
        ticket.extend(ticket_tools());
        let mut brain = session.clone();
        brain.extend(brain_tools());
        let mut doc_claude = session.clone();
        doc_claude.extend(doc_claude_tools());
        Self {
            session: Value::Array(session),
            run: Value::Array(run),
            goal: Value::Array(goal),
            coordinator: Value::Array(coordinator),
            ticket: Value::Array(ticket),
            brain: Value::Array(brain),
            doc_claude: Value::Array(doc_claude),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Claude Code keeps 2,048 characters of a server's instructions, counted
    /// as JavaScript counts them, and cuts the rest off with "… [truncated]".
    #[test]
    fn the_instructions_fit_what_claude_code_keeps() {
        let length = INSTRUCTIONS.encode_utf16().count();
        assert!(
            length <= 2048,
            "INSTRUCTIONS is {length} characters; Claude Code keeps 2048"
        );
    }

    #[test]
    fn the_instructions_say_how_to_ask_before_the_board() {
        let ask = INSTRUCTIONS.find("call ask").unwrap();
        assert!(ask < INSTRUCTIONS.find("create_note").unwrap());
        assert!(INSTRUCTIONS.contains("instead of AskUserQuestion or prose"));
    }
}
