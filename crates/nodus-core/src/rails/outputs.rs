//! What a rail's arrows do with a ticket done on it (RAIL-100…RAIL-107): the
//! board moves or copies it to the next rail and adds its line to a sticky
//! note (`Board::send_along`), along only the arrows to the rails its
//! session picked with `send_to` when it picked any (RAIL-148); the core
//! delivers the messages to linked Claude cards (16 QUEUE-013: typed in when
//! idle, resumed when stopped, queued while it works), then steps the board,
//! so a moved ticket's next rail starts it at once.

use nodus_board::rails::RailMessage;

use crate::Nodus;

impl Nodus {
    /// RAIL-100, RAIL-105, RAIL-107: a done ticket sent along its rail's
    /// arrows. Tickets done one after another act in that order, since
    /// each acts as it's done.
    pub(crate) async fn act_on_outputs(&self, project_id: &str, ticket_id: &str) {
        let messages = self.inner.board.send_along(project_id, ticket_id);
        self.deliver_rail_messages(project_id, messages).await;
    }

    /// RAIL-105, RAIL-107: what a rail's arrows send Claude cards,
    /// delivered; then the board is stepped.
    pub(crate) async fn deliver_rail_messages(&self, project_id: &str, messages: Vec<RailMessage>) {
        for message in messages {
            if let Err(err) = self
                .sessions()
                .deliver(project_id, &message.session_id, &message.text)
                .await
            {
                tracing::warn!("[rails] couldn't tell {}: {err}", message.session_id);
            }
        }
        self.inner.poke_rails(project_id);
    }
}
