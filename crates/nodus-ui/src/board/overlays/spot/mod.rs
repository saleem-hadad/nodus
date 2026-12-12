//! Speaking to Claude on the spot (spec 11 BUBBLE, RING-010): held still in
//! the ring's middle, the board listens there, and letting go sends what was
//! heard at once. A marker waits on the spot while Claude (Haiku) decides in
//! the background whether it's a session (and on which model), a sticky note
//! or a view, which then lands with its top left on the spot. This file holds
//! the state and what it does; `view.rs` draws the markers and the mic's
//! pill. The board's side (`submit_from_bubble`) is in `board/bar.rs`.

mod view;

use gpui::{AppContext as _, Context, Entity, Window};
use nodus_board::geometry::Point;
use nodus_domain::js;
use nodus_voice::controller::Phase;

use crate::board::canvas::BoardCanvas;
use crate::usage::Via;
use crate::voice::Mic;

/// Something said on the board, while Claude decides where it goes
/// (BUBBLE-030).
pub(crate) struct Asking {
    pub id: usize,
    pub at: Point,
    pub text: String,
}

impl BoardCanvas {
    /// BUBBLE-030: a marker waits at `at` while Claude decides where `text`
    /// goes, then it's made there; with no answer, it's a session on Claude
    /// Code's own model. Asks run side by side, and each keeps its board
    /// until it's made, should the project change meanwhile.
    pub(crate) fn ask_claude(&mut self, text: String, at: Point, cx: &mut Context<'_, Self>) {
        self.overlays.asking_key += 1;
        let id = self.overlays.asking_key;
        self.overlays.asking.push(Asking {
            id,
            at,
            text: text.clone(),
        });
        let project = self.board.as_ref().map(|b| b.project.name.clone()).unwrap_or_default();
        let nodus = self.state.read(cx).nodus.clone();
        let canvas = cx.entity();
        cx.spawn(async move |_, cx| {
            let route = nodus.capture().route_bubble(&text, &project).await.ok().flatten();
            let made = canvas.update(cx, |c, cx| {
                c.overlays.asking.retain(|a| a.id != id);
                cx.notify();
                c.submit_from_bubble(text, route.map(|g| g.route), at, cx)
            });
            made.await;
            drop(canvas);
        })
        .detach();
        cx.notify();
    }

    /// The board's mic, made the first time it's used: what it hears is
    /// asked at the spot the recording started (BUBBLE-042).
    fn voice_mic(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Entity<Mic> {
        if let Some(mic) = &self.overlays.voice {
            return mic.clone();
        }
        let nodus = self.state.read(cx).nodus.clone();
        let me = cx.entity().downgrade();
        let mic = cx.new(|cx| {
            Mic::new(
                &nodus,
                self.project_id.clone(),
                std::rc::Rc::new(move |said: String, cx: &mut gpui::App| {
                    if let Some(c) = me.upgrade() {
                        c.update(cx, |c, cx| {
                            if let Some(at) = c.overlays.voice_at.take()
                                && !js::trim(&said).is_empty()
                            {
                                c.ask_claude(js::trim(&said).to_owned(), at, cx);
                            }
                        });
                    }
                }),
                window,
                cx,
            )
        });
        cx.observe(&mic, |_, _, cx| cx.notify()).detach();
        self.overlays.voice = Some(mic.clone());
        mic
    }

    /// RING-010 (BUBBLE-040): held still in the ring's middle, the board
    /// starts listening for its spot.
    pub(crate) fn voice_hold(&mut self, at: Point, window: &mut Window, cx: &mut Context<'_, Self>) {
        let mic = self.voice_mic(window, cx);
        let m = mic.read(cx);
        if m.phase() == Phase::Idle {
            self.overlays.voice_at = Some(at);
            m.record(Via::Ring);
        }
        cx.notify();
    }

    /// RING-011 (BUBBLE-041): letting go sends what was heard. Let go while
    /// the mic was still opening, nothing was heard, and it stops; what's
    /// being written down still goes.
    pub(crate) fn voice_let_go(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(mic) = &self.overlays.voice {
            let m = mic.read(cx);
            match m.phase() {
                Phase::Recording => m.stop(),
                Phase::Opening => m.cancel(),
                Phase::Idle | Phase::Transcribing => {}
            }
        }
        cx.notify();
    }
}
