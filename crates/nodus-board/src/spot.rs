//! Where floating capture puts what it makes on a board (07 CAP-133), which
//! a phone works out too, on the board its machine sends (27 MOB-164).

use nodus_domain::BoardSnapshot;
use nodus_domain::js;
use nodus_store::BoardState;

use crate::geometry::{Point, Size, card_size, dock_rect, find_free_spot};
use crate::notes::{obstacles, rightmost_card};

/// Where captures go when the board window isn't open: its default size.
pub const DEFAULT_WINDOW: (f64, f64) = (1440.0, 920.0);

/// Near the middle of the board as the window last showed it, in the
/// nearest free spot (CAP-133); without a saved view of it, right of the
/// right-most card, else right of the archive dock.
pub fn spot_on_board(board: &BoardState, size: Size, window: (f64, f64)) -> Point {
    let dock = dock_rect(board.archive);
    let preferred = match board.viewport {
        Some(vp) if vp.zoom > 0.0 => Point {
            x: (window.0 / 2.0 - vp.x) / vp.zoom - size.w / 2.0,
            y: (window.1 / 2.0 - vp.y) / vp.zoom - size.h / 2.0,
        },
        _ => match rightmost_card(board) {
            Some(card) => Point {
                x: card.x + card_size(Some(card)).w + 32.0,
                y: card.y,
            },
            None => Point {
                x: dock.x + dock.w + 80.0,
                y: dock.y,
            },
        },
    };
    let spot = find_free_spot(preferred, &obstacles(board, None), Some(dock), size);
    Point {
        x: js::round(spot.x),
        y: js::round(spot.y),
    }
}

/// A board as a machine sent it (`board:load`), as [`spot_on_board`]
/// reads it: its cards as they came, with no view of it saved.
pub fn board_of(snapshot: BoardSnapshot) -> BoardState {
    let mut board = BoardState {
        archive: snapshot.archive,
        ..BoardState::default()
    };
    for card in snapshot.cards {
        board.nodes.insert(card.node.session_id.clone(), card.node);
    }
    for note in snapshot.notes {
        board.notes.insert(note.id.clone(), note);
    }
    for view in snapshot.views {
        board.views.insert(view.id.clone(), view);
    }
    for shape in snapshot.shapes {
        board.shapes.insert(shape.id.clone(), shape);
    }
    for tile in snapshot.tiles {
        board.tiles.insert(tile.id.clone(), tile);
    }
    for rail in snapshot.rails {
        board.rails.insert(rail.id.clone(), rail);
    }
    for ticket in snapshot.tickets {
        board.tickets.insert(ticket.id.clone(), ticket);
    }
    for doc in snapshot.docs {
        board.docs.insert(doc.id.clone(), doc);
    }
    board
}
