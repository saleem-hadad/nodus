//! Selection asks, part 6 (spec 26 ASK-080…ASK-099): Change, the pick's
//! third outcome. The ask runs in a Claude session kept off the board, as
//! an answer's does, told to change the board at once with its board tools
//! (part 5); what it changes glows, and its turn is one step in ⌘Z's
//! history (BOARD-197). When the turn ends, a pill over the board says what
//! changed; when it answered in words instead, the answer bubble shows
//! them. Switching the chip away takes the change back first.

use std::time::{Duration, Instant};

use gpui::{Context, Task};
use nodus_board::change_words::change_words;
use nodus_board::drawing::{Change, Edit, Thing};
use nodus_domain::{Rect, SessionStatus};

use super::answer::{AnswerBubble, AskRun, thinking_words};
use super::canvas::BoardCanvas;
use crate::platform::keys;

/// How often a change's session is looked at while it runs.
const POLL: Duration = Duration::from_millis(400);
/// ASK-084: how long a change's session may go unseen at work before the
/// bubble takes it over, and how long one that isn't running is given to
/// start.
const NOT_STARTED: Duration = Duration::from_secs(15);
const STARTING: Duration = Duration::from_secs(3);
/// How many asks' changes are kept, for their steps (ASK-087).
const KEPT: usize = 8;

/// An ask that went as a change (ASK-082), while it runs and after.
pub(crate) struct ChangeRun {
    /// Its own number, and the ask it runs (`AskRun::id`).
    pub seq: u64,
    pub id: u64,
    /// What was asked, about what's in `anchor` (board units), and what a
    /// bubble says while it thinks, for when it answers in words.
    pub text: String,
    pub anchor: Rect,
    pub first_words: String,
    /// Its session, once started, and when it was asked.
    pub session_id: Option<String>,
    pub asked_at: Instant,
    /// Its session was seen at work, or changed something; its turn ended.
    pub worked: bool,
    pub ended: bool,
    /// ASK-085: the mark of its turn's step in the history, once its board
    /// tools changed something.
    pub mark: Option<u64>,
    /// ASK-086: what its pill said it changed.
    pub words: Option<String>,
    _poll: Option<Task<()>>,
}

/// ASK-084: where a change's turn is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    /// Claude is at it, or starting.
    Going,
    /// Its turn ended, or its process went.
    Over,
    /// It waits on the user, or wasn't seen at work in time: the bubble
    /// shows it.
    Stuck,
}

/// ASK-084: a change's turn, from its session's `status`, whether it runs
/// (`live`), whether it was seen at work, and how long since it was asked.
pub(crate) fn change_turn(status: SessionStatus, live: bool, worked: bool, since: Duration) -> Turn {
    match status {
        SessionStatus::Working => Turn::Going,
        SessionStatus::Waiting if worked && live => Turn::Stuck,
        _ if worked => Turn::Over,
        _ if !live && since >= STARTING => Turn::Over,
        _ if since >= NOT_STARTED => Turn::Stuck,
        _ => Turn::Going,
    }
}

/// ASK-090: the ids a change took off the board: the cards it archived, and
/// what it deleted.
pub(crate) fn taken_off(change: &Change) -> Vec<String> {
    fn gone<T: Thing>(edits: &[Edit<T>], out: &mut Vec<String>) {
        out.extend(edits.iter().filter_map(|e| match e {
            (Some(b), None) => Some(b.key().to_owned()),
            _ => None,
        }));
    }
    let mut out: Vec<String> = change
        .cards
        .iter()
        .filter_map(|(b, a)| {
            a.as_ref()
                .filter(|a| a.archived && b.as_ref().is_some_and(|b| !b.archived))
        })
        .map(|a| a.session_id.clone())
        .collect();
    gone(&change.notes, &mut out);
    gone(&change.shapes, &mut out);
    gone(&change.views, &mut out);
    gone(&change.docs, &mut out);
    gone(&change.frames, &mut out);
    gone(&change.links, &mut out);
    out
}

/// ASK-087: the pill once a change is made, or made again: what it changed,
/// then how to take it back.
pub(crate) fn changed_pill(words: &str) -> (String, String) {
    (words.to_owned(), format!("{} takes it back", keys("⌘Z")))
}

/// ASK-087: the pill once ⌘Z took a change back.
pub(crate) fn taken_back_pill() -> (String, String) {
    ("Took the ask back".to_owned(), format!("{} does it again", keys("⇧⌘Z")))
}

impl BoardCanvas {
    /// ASK-082: the live ask runs as a change: a session kept off the board,
    /// on the context as it was when asked, the text and the pick's model,
    /// told to change the board at once (ASK-083), and followed until its
    /// turn ends (ASK-084).
    pub(super) fn run_change(&mut self, run: &AskRun, cx: &mut Context<'_, Self>) {
        self.overlays.change_seq += 1;
        let seq = self.overlays.change_seq;
        let changes = &mut self.overlays.changes;
        changes.push(ChangeRun {
            seq,
            id: run.id,
            text: run.text.clone(),
            anchor: run.bounds,
            first_words: thinking_words(true, run.count, run.one),
            session_id: None,
            asked_at: Instant::now(),
            worked: false,
            ended: false,
            mark: None,
            words: None,
            _poll: None,
        });
        // The oldest that ended go first.
        while changes.len() > KEPT {
            let i = changes.iter().position(|r| r.ended).unwrap_or(0);
            changes.remove(i);
        }
        let opts = Self::ask_session(run);
        let nodus = self.state.read(cx).nodus.clone();
        let rt = crate::board::core_rt(cx);
        let project_id = self.project_id.clone();
        cx.spawn(async move |this, cx| {
            let created = crate::board::on_core(&rt, async move {
                nodus.sessions().create_answer(&project_id, &opts, true).await
            })
            .await;
            let _ = this.update(cx, |c, cx| {
                let ours = c.overlays.changes.iter().any(|r| r.seq == seq);
                match created {
                    Ok(card) => {
                        let id = card.node.session_id.clone();
                        c.state.update(cx, |s, cx| s.upsert_card(card, cx));
                        match c.overlays.changes.iter_mut().find(|r| r.seq == seq) {
                            Some(r) => {
                                r.session_id = Some(id);
                                c.follow_change(seq, cx);
                            }
                            // ASK-088: switched away while it started.
                            None => c.archive_quietly(&[id], cx),
                        }
                    }
                    Err(err) if ours => {
                        c.overlays.changes.retain(|r| r.seq != seq);
                        c.show_toast(format!("Couldn’t start Claude: {}", err.ipc_message()), cx);
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// ASK-043, ASK-084: the ask `id`'s change is still at work: ✦ in the
    /// bar twinkles meanwhile.
    pub(crate) fn changing(&self, id: u64) -> bool {
        self.overlays.changes.iter().any(|r| r.id == id && !r.ended)
    }

    /// ASK-085: a session's board tools changed something, taking `off`
    /// off the board ([`taken_off`]): an ask's change knows its turn's step
    /// by its mark, and ASK-090 what it took off leaves what its ask
    /// picked, so the chip stays live.
    pub(crate) fn change_marked(&mut self, session_id: &str, off: &[String]) {
        let Some(mark) = self.history.turn_of(session_id) else {
            return;
        };
        let Some(r) = self
            .overlays
            .changes
            .iter_mut()
            .find(|r| r.session_id.as_deref() == Some(session_id))
        else {
            return;
        };
        r.mark = Some(mark);
        r.worked = true;
        let id = r.id;
        if let Some(run) = self.overlays.ask_run.as_mut().filter(|run| run.id == id) {
            run.key.retain(|k| !off.contains(k));
        }
    }

    /// ASK-084: looks at the change's session every [`POLL`] until its turn
    /// is over.
    fn follow_change(&mut self, seq: u64, cx: &mut Context<'_, Self>) {
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if !this.update(cx, |c, cx| c.look_at_change(seq, cx)).unwrap_or(false) {
                    break;
                }
            }
        });
        if let Some(r) = self.overlays.changes.iter_mut().find(|r| r.seq == seq) {
            r._poll = Some(task);
        }
    }

    /// One look at a change's session: false once its turn is over.
    fn look_at_change(&mut self, seq: u64, cx: &mut Context<'_, Self>) -> bool {
        let Some(session) = self
            .overlays
            .changes
            .iter()
            .find(|r| r.seq == seq && !r.ended)
            .and_then(|r| r.session_id.clone())
        else {
            return false;
        };
        let (status, live) = self
            .any_card(&session)
            .map_or((SessionStatus::Done, false), |k| (k.status, k.live));
        let Some(r) = self.overlays.changes.iter_mut().find(|r| r.seq == seq) else {
            return false;
        };
        r.worked |= status == SessionStatus::Working;
        match change_turn(status, live, r.worked, r.asked_at.elapsed()) {
            Turn::Going => true,
            turn => {
                self.change_over(seq, turn, cx);
                false
            }
        }
    }

    /// ASK-086, ASK-089: a change's turn is over. What it changed is said in
    /// the pill, and its session goes to the archive; when it changed
    /// nothing (it answered in words), waits on the user or never started,
    /// the answer bubble shows its session instead.
    fn change_over(&mut self, seq: u64, turn: Turn, cx: &mut Context<'_, Self>) {
        let Some(i) = self.overlays.changes.iter().position(|r| r.seq == seq) else {
            return;
        };
        let words = match (turn, self.overlays.changes[i].mark) {
            (Turn::Over, Some(mark)) => self.history.turn_change(mark).and_then(change_words),
            _ => None,
        };
        let r = &mut self.overlays.changes[i];
        r.ended = true;
        let session = r.session_id.clone();
        if let Some(words) = words {
            r.words = Some(words.clone());
            let (message, hint) = changed_pill(&words);
            self.show_pill(message, hint, cx);
            if let Some(session) = session {
                self.archive_quietly(&[session], cx);
            }
            return;
        }
        // Another ask's bubble is up: its words stay in its card, archived.
        if self.overlays.answer.is_some() {
            if let Some(session) = session {
                self.archive_quietly(&[session], cx);
            }
            return;
        }
        let r = &self.overlays.changes[i];
        let mut bubble = AnswerBubble::asked(r.id, r.anchor, r.text.clone(), r.first_words.clone());
        bubble.session_id = session;
        bubble.worked = r.worked;
        bubble.asked_at = r.asked_at;
        self.overlays.answer = Some(bubble);
        self.poll_answer(cx);
        cx.notify();
    }

    /// ASK-088: the ask `id`'s change taken back before it runs again
    /// another way: a session still at it stops (archived), and its step
    /// comes out of the history and off the board, whatever the user did
    /// since. One still starting is archived once it has.
    pub(super) fn take_back_change(&mut self, id: u64, cx: &mut Context<'_, Self>) {
        let (gone, kept): (Vec<ChangeRun>, Vec<ChangeRun>) = std::mem::take(&mut self.overlays.changes)
            .into_iter()
            .partition(|r| r.id == id);
        self.overlays.changes = kept;
        for r in gone {
            if !r.ended
                && let Some(session) = &r.session_id
            {
                self.archive_quietly(std::slice::from_ref(session), cx);
            }
            if let Some(step) = r.mark.and_then(|mark| self.history.take_back(mark)) {
                self.apply_step(step, cx);
            }
        }
    }

    /// ASK-087: ⌘Z took back an ask's change (`back`), or ⇧⌘Z made it again
    /// (the step's `turn`): the pill says so.
    pub(crate) fn ask_step_moved(&mut self, turn: Option<u64>, back: bool, cx: &mut Context<'_, Self>) {
        let Some(words) = turn
            .and_then(|mark| self.overlays.changes.iter().find(|r| r.mark == Some(mark)))
            .and_then(|r| r.words.clone())
        else {
            return;
        };
        let (message, hint) = if back { taken_back_pill() } else { changed_pill(&words) };
        self.show_pill(message, hint, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn ask_084_a_change_goes_on_until_its_turn_ends() {
        use SessionStatus::{Done, Waiting, Working};
        // Starting: the session says done before its prompt goes in.
        assert_eq!(change_turn(Done, true, false, S), Turn::Going);
        assert_eq!(change_turn(Working, true, true, S * 20), Turn::Going);
        assert_eq!(change_turn(Done, true, true, S * 20), Turn::Over);
        // It waits on the user: the bubble shows it.
        assert_eq!(change_turn(Waiting, true, true, S * 5), Turn::Stuck);
        // Never seen at work: its process went, or it hasn't started.
        assert_eq!(change_turn(Done, false, false, S * 4), Turn::Over);
        assert_eq!(change_turn(Done, true, false, S * 15), Turn::Stuck);
    }

    #[test]
    fn ask_090_what_a_change_took_off_the_board_leaves_what_was_picked() {
        let card = |archived: bool| -> nodus_domain::BoardNode {
            serde_json::from_value(serde_json::json!({
                "sessionId": "card", "x": 0, "y": 0, "archived": archived, "createdAt": 0
            }))
            .unwrap()
        };
        let note: nodus_domain::BoardNote = serde_json::from_value(serde_json::json!({
            "id": "note", "text": "x", "color": "yellow", "x": 0, "y": 0, "createdAt": 0
        }))
        .unwrap();
        let mut moved = note.clone();
        moved.x = 300.0;
        let change = Change {
            cards: vec![(Some(card(false)), Some(card(true)))],
            notes: vec![(Some(note.clone()), None), (Some(note), Some(moved))],
            ..Change::default()
        };
        assert_eq!(taken_off(&change), ["card", "note"]);
        // Restored from the archive: still on the board.
        let back = Change {
            cards: vec![(Some(card(true)), Some(card(false)))],
            ..Change::default()
        };
        assert!(taken_off(&back).is_empty());
    }

    #[test]
    fn ask_087_the_pill_says_what_changed_and_how_to_take_it_back() {
        assert_eq!(
            changed_pill("Moved 2 notes and made them green"),
            (
                "Moved 2 notes and made them green".to_owned(),
                format!("{} takes it back", keys("⌘Z"))
            )
        );
        assert_eq!(
            taken_back_pill(),
            ("Took the ask back".to_owned(), format!("{} does it again", keys("⇧⌘Z")))
        );
        if cfg!(target_os = "macos") {
            assert_eq!(changed_pill("x").1, "⌘Z takes it back");
            assert_eq!(taken_back_pill().1, "⇧⌘Z does it again");
        }
    }
}
