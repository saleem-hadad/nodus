//! Others on a server board (SRV-180…182): who's there, where their
//! pointers are, and following one of them.
//!
//! - [`Peers`] holds what the server last said of the board on show, each
//!   pointer gliding from where it was drawn to where it is now, the
//!   avatars of the people there, and whom this window follows.
//! - The canvas tells the server where this person is: at most every 50 ms,
//!   only when something changed, and the same again every 4 s so someone
//!   reading quietly stays on the board ([`BoardCanvas::share_presence`]).
//! - A pointer moving draws the canvas again each frame until it arrives,
//!   but only the canvas: what's notified is [`Peers`], which no node draws
//!   from, so the nodes keep their drawings (`node_view::partial_frame`).
//! - Following someone flies this viewport to theirs at each update, until
//!   this person pans, zooms or presses Esc.
//! - A server board's call (UI-343…UI-347): who's in each board's call, as
//!   its server last said (`ev:call`), and this app's own call from the
//!   core, levels and all, live here too, so a voice moving a ring redraws
//!   the title bar and not the board's nodes.
//! - The call's finishing touches: the pointer of someone talking glows
//!   under it with their voice (BOARD-198), someone's voice prompt marks
//!   their avatar (UI-348), and talking while muted says so under Mute
//!   (UI-349).

pub use crate::state::peers::*;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, BoxShadow, Context, Corners, Entity, FontWeight, Hsla, InteractiveElement, IntoElement,
    MouseButton, ParentElement, PathBuilder, Rgba, StatefulInteractiveElement, Styled, Window, canvas, deferred, div,
    point, px, size,
};
use nodus_core::PRESENCE_EVERY;
use nodus_core::{CallPhase, MyCall};
use nodus_domain::{BoardPoint, CallPerson, ServerState, Viewport};

use super::canvas::BoardCanvas;
use super::hud::rgba_mix;
use super::viewport;
use crate::components::frosted::frosted;
use crate::components::icon::{Icon, icon};
use crate::components::tooltip::native_tooltip;
use crate::platform::Platform;
use crate::state::{AppState, Route};
use crate::theme::tokens::*;
use crate::theme::{self, fonts};

impl BoardCanvas {
    /// The flow point at the centre of the canvas, and the zoom: what this
    /// person looks at, as followers see it.
    fn view_centre(&self) -> Option<Viewport> {
        let (w, h) = self.canvas_size();
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let (x, y) = viewport::to_flow(self.viewport, w / 2.0, h / 2.0);
        Some(Viewport {
            x,
            y,
            zoom: self.viewport.zoom,
        })
    }

    /// SRV-180: tells the server where this person is on a server board,
    /// when that changed: at once, or once 50 ms have passed since the last
    /// time.
    pub fn share_presence(&mut self, cx: &mut Context<'_, Self>) {
        if self.board.is_none() || self.read_only() || !self.on_server(cx) {
            return;
        }
        let cursor = self.pointer.filter(|p| self.bounds.contains(p)).map(|p| {
            let at = self.to_flow(p);
            BoardPoint { x: at.x, y: at.y }
        });
        let now = (cursor, self.view_centre());
        if self.presence.last == Some(now) {
            return;
        }
        if let Some(sent) = self.presence.sent_at.filter(|at| at.elapsed() < PRESENCE_EVERY) {
            if self.presence.pending.is_none() {
                let wait = PRESENCE_EVERY.saturating_sub(sent.elapsed());
                self.presence.pending = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |c, cx| {
                        c.presence.pending = None;
                        c.share_presence(cx);
                    });
                }));
            }
            return;
        }
        self.send_presence(now, cx);
    }

    fn send_presence(&mut self, (cursor, view): (Option<BoardPoint>, Option<Viewport>), cx: &mut Context<'_, Self>) {
        let nodus = self.state.read(cx).nodus.clone();
        nodus.board().presence(&self.project_id, cursor, view);
        self.presence.last = Some((cursor, view));
        self.presence.sent_at = Some(Instant::now());
        if self.presence.left.is_none() {
            self.presence.left = Some(Leave {
                nodus,
                project_id: self.project_id.clone(),
            });
        }
        if self.presence.keepalive.is_none() {
            self.presence.keepalive = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(KEEPALIVE).await;
                    let again = this.update(cx, |c, cx| {
                        if let Some(last) = c.presence.last {
                            c.send_presence(last, cx);
                        }
                    });
                    if again.is_err() {
                        return;
                    }
                }
            }));
        }
    }

    fn peers(&self, cx: &App) -> Entity<Peers> {
        self.state.read(cx).peers.clone()
    }

    /// SRV-182: flies to the view of the one followed when it moved.
    pub fn follow_step(&mut self, cx: &mut Context<'_, Self>) {
        let peers = self.peers(cx);
        let view = {
            let peers = peers.read(cx);
            let Some(following) = peers.following(&self.project_id) else {
                self.presence.followed = None;
                return;
            };
            peers
                .on_board(&self.project_id)
                .iter()
                .find(|p| p.login == following.login && p.device == following.device)
                .and_then(|p| p.view)
        };
        let Some(view) = view.filter(|v| self.presence.followed != Some(*v)) else {
            return;
        };
        self.presence.followed = Some(view);
        let (w, h) = self.canvas_size();
        let to = Viewport {
            x: w / 2.0 - view.x * view.zoom,
            y: h / 2.0 - view.y * view.zoom,
            zoom: view.zoom,
        };
        self.presence.following_moves = true;
        self.fly_to(to, FOLLOW_MS, cx);
        self.presence.following_moves = false;
    }

    /// SRV-182: this person moved the viewport themselves: following stops.
    /// Whether it was following.
    pub fn stop_following(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if self.presence.following_moves {
            return false;
        }
        let peers = self.peers(cx);
        if peers.read(cx).following(&self.project_id).is_none() {
            return false;
        }
        self.presence.followed = None;
        peers.update(cx, Peers::unfollow)
    }

    /// The others' pointers, each in its colour with its login, over the
    /// nodes and the ink, and a glow under the pointer of someone talking
    /// in this app's call (BOARD-198). A gliding one asks for the next
    /// frame for [`Peers`] alone; so do the call's levels.
    pub fn render_cursors(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let peers = self.peers(cx);
        let now = Instant::now();
        let (w, h) = self.canvas_size();
        let mut gliding = false;
        let read = peers.read(cx);
        let talking = talking_in(read.my_call(), read.call_people(&self.project_id), &self.project_id);
        let cursors: Vec<(f32, f32, Hsla, String, f32)> = read
            .on_board(&self.project_id)
            .iter()
            .filter_map(|peer| {
                let (at, moving) = peer.cursor_at(now)?;
                gliding |= moving;
                let (x, y) = viewport::to_screen(self.viewport, at.x, at.y);
                let shown = (-40.0..w + 40.0).contains(&x) && (-40.0..h + 40.0).contains(&y);
                let level = talking
                    .iter()
                    .find(|(login, device, _)| *login == peer.login && *device == peer.device)
                    .map_or(0.0, |(_, _, level)| *level);
                shown.then(|| (x as f32, y as f32, peer.color, peer.login.clone(), level))
            })
            .collect();
        if gliding {
            let id = peers.entity_id();
            window.on_next_frame(move |_, cx| cx.notify(id));
        }
        if cursors.is_empty() {
            return None;
        }
        let arrows = cursors
            .iter()
            .map(|(x, y, color, _, level)| (*x, *y, *color, *level))
            .collect::<Vec<_>>();
        let pointers = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                // Every glow under every pointer.
                for (x, y, color, level) in &arrows {
                    if *level > 0.0 {
                        paint_glow(window, bounds.origin + point(px(*x), px(*y)), *color, *level);
                    }
                }
                for (x, y, color, _) in &arrows {
                    paint_pointer(window, bounds.origin + point(px(*x), px(*y)), *color);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let labels = cursors.into_iter().map(|(x, y, color, login, _)| {
            div()
                .absolute()
                .left(px(x + 11.))
                .top(px(y + 17.))
                .h(px(18.))
                .px(px(6.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .bg(color)
                .font_family(fonts::UI)
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui::white())
                .whitespace_nowrap()
                .child(login)
        });
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(pointers)
                .children(labels)
                .into_any_element(),
        )
    }

    /// SRV-182: the board framed in the colour of the one followed, and
    /// `Following @login` at its top right; a click there stops.
    pub fn render_following(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let peers = self.peers(cx);
        let (login, color) = {
            let read = peers.read(cx);
            let following = read.following(&self.project_id)?;
            let color = read
                .on_board(&self.project_id)
                .iter()
                .find(|p| p.login == following.login)
                .map(|p| p.color)?;
            (following.login.clone(), color)
        };
        let t = theme::tokens(cx);
        let me = cx.entity().downgrade();
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .border_2()
                .border_color(color)
                .child(
                    div()
                        .id("board-following")
                        .absolute()
                        .top(px(12.))
                        .right(px(14.))
                        .occlude()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .h(px(30.))
                        .pl(px(10.))
                        .pr(px(12.))
                        .rounded(px(10.))
                        .border_2()
                        .border_color(color)
                        .map(|d| frosted(d, rgba_mix(t.bg_elevated, 0.86), 20., 1.6))
                        .shadow(t.md())
                        .font_family(fonts::UI)
                        .text_size(TEXT_SM)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_primary)
                        .cursor_pointer()
                        .tooltip(native_tooltip("Stop following (Esc)".into()))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            if let Some(c) = me.upgrade() {
                                c.update(cx, |c, cx| {
                                    c.stop_following(cx);
                                });
                            }
                        })
                        .child(div().size(px(8.)).rounded_full().bg(color))
                        .child(format!("Following @{login}")),
                )
                .into_any_element(),
        )
    }
}

/// BOARD-198: who's talking in `call`, this app's, on `project`'s board,
/// whose `people` are in it, each device once with their level: nobody
/// unless this app is in that call.
fn talking_in(call: Option<&MyCall>, people: &[CallPerson], project: &str) -> Vec<(String, String, f32)> {
    let Some(call) = call.filter(|c| c.project_id == project && c.phase != CallPhase::Joining) else {
        return Vec::new();
    };
    people
        .iter()
        .filter(|p| Some(p.slot) != call.slot)
        .map(|p| (p.login.clone(), p.device.clone(), call.level(p.slot)))
        .filter(|(_, _, level)| *level > TALKING)
        .collect()
}

/// BOARD-198: how wide a glow is at `level` (0–1), and how strong its
/// colour.
fn glow(level: f32) -> (f32, f32) {
    let level = level.clamp(0.0, 1.0);
    let across = GLOW * (0.6 + 0.8 * level);
    (across, GLOW_ALPHA * (level / GLOW_FULL_FROM).min(1.0))
}

/// BOARD-198: a soft disc in `color` under a pointer whose tip is at `tip`,
/// sized by `level` (0–1), and fading in with it.
fn paint_glow(window: &mut Window, tip: gpui::Point<gpui::Pixels>, color: Hsla, level: f32) {
    let (across, alpha) = glow(level);
    let centre = tip + point(px(GLOW_AT.0), px(GLOW_AT.1));
    window.paint_drop_shadows(
        Bounds::centered_at(centre, size(px(across), px(across))),
        Corners::all(px(across / 2.)),
        &[BoxShadow {
            color: color.opacity(alpha),
            offset: point(px(0.), px(0.)),
            blur_radius: px(GLOW_BLUR),
            spread_radius: px(0.),
            inset: false,
        }],
    );
}

/// An arrow pointer with its tip at `tip`: filled in `color`, edged white.
fn paint_pointer(window: &mut Window, tip: gpui::Point<gpui::Pixels>, color: Hsla) {
    const SHAPE: [(f32, f32); 7] = [
        (0.0, 0.0),
        (0.0, 16.0),
        (4.4, 12.2),
        (7.2, 18.4),
        (9.8, 17.2),
        (7.1, 11.2),
        (12.6, 11.2),
    ];
    let at = |(x, y): (f32, f32)| tip + point(px(x), px(y));
    let mut fill = PathBuilder::fill();
    let mut edge = PathBuilder::stroke(px(1.5));
    fill.move_to(at(SHAPE[0]));
    edge.move_to(at(SHAPE[0]));
    for corner in &SHAPE[1..] {
        fill.line_to(at(*corner));
        edge.line_to(at(*corner));
    }
    fill.close();
    edge.close();
    if let Ok(path) = edge.build() {
        window.paint_path(path, gpui::white());
    }
    if let Ok(path) = fill.build() {
        window.paint_path(path, color);
    }
}

/// UI-343: the headphones button as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
struct JoinButton {
    /// How many are in the board's call; none shows no number.
    count: usize,
    tip: String,
    enabled: bool,
    /// Joining: a spinner in place of the headphones.
    spinning: bool,
}

/// UI-343: the headphones button on a server board whose server says
/// `calls` and is connected; none elsewhere.
fn join_button_state(
    server: Option<&nodus_domain::ServerInfo>,
    people: &[CallPerson],
    joining: bool,
    mac: bool,
) -> Option<JoinButton> {
    server.filter(|s| s.calls && s.state == ServerState::Connected)?;
    let count = people.len();
    let (tip, enabled, spinning) = if !mac {
        ("Calls are on the Mac for now".to_owned(), false, false)
    } else if joining {
        ("Joining the call…".to_owned(), false, true)
    } else if count >= nodus_core::CALL_LIMIT {
        (nodus_core::CALL_FULL.to_owned(), false, false)
    } else if count == 0 {
        ("Join the call · nobody’s in it yet".to_owned(), true, false)
    } else {
        let logins: Vec<&str> = people.iter().map(|p| p.login.as_str()).collect();
        (format!("Join the call · {}", logins.join(", ")), true, false)
    };
    Some(JoinButton {
        count,
        tip,
        enabled,
        spinning,
    })
}

/// UI-345: what an in-call avatar's tooltip says of someone who isn't on
/// the board: the board they're on, by its name here.
fn away_tip(person: &CallPerson, names: &HashMap<String, String>) -> String {
    match person.board.as_deref() {
        Some(board) => match names.get(board) {
            Some(name) => format!("@{} · in the call from {name}", person.login),
            None => format!("@{} · in the call from another board", person.login),
        },
        None => format!("@{} · in the call, not on a board", person.login),
    }
}

/// What clicking an avatar does.
type FaceClick = Box<dyn Fn(&mut App)>;

/// One avatar in the title bar (UI-334, UI-345).
struct Face {
    login: String,
    color: Hsla,
    tip: String,
    /// Away from the board, or your own while reconnecting.
    dim: bool,
    /// The one followed: its ring filled.
    filled: bool,
    /// Their voice, 0–1: the ring swells with it.
    level: f32,
    /// Their voice prompt is recording (UI-348): a mark instead of the swell.
    prompting: bool,
    /// Following them, for someone on the board.
    on_click: Option<FaceClick>,
}

impl Face {
    /// UI-348: talking to Claude: the mark, and the tooltip saying so.
    fn talking_to_claude(mut self) -> Self {
        self.prompting = true;
        self.tip.push_str(" · talking to Claude");
        self
    }
}

/// A ring `width` wide just outside a circle `size` across, in `color`: a
/// voice's swell. GPUI's shadows keep their box's corner radius as they
/// spread, which would square a round one off.
fn swell(size: f32, width: f32, color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .top(px(-width))
        .left(px(-width))
        .size(px(size + 2. * width))
        .rounded_full()
        .border(px(width))
        .border_color(color)
}

/// UI-348: a voice prompt recording: a speech bubble on the title bar's
/// surface, over the avatar's bottom right.
fn claude_mark(t: Tokens) -> impl IntoElement {
    div()
        .absolute()
        .right(px(-4.))
        .bottom(px(-4.))
        .flex()
        .items_center()
        .justify_center()
        .size(px(13.))
        .rounded_full()
        .bg(t.titlebar_surface)
        .child(icon(Icon::MessageSquare, 9., 2., t.text_secondary))
}

fn face(id: (&'static str, usize), first: bool, f: Face, file: Option<PathBuf>, t: Tokens) -> AnyElement {
    // The avatar, 1.5px in, and its 2px ring.
    const SIZE: f32 = 20. + 2. * (1.5 + 2.);
    let halo = (f.level > 0.0 && !f.prompting).then(|| swell(SIZE, f.level * SWELL, f.color.opacity(SWELL_ALPHA)));
    div()
        .id(id)
        .relative()
        .flex_none()
        .when(!first, |d| d.ml(px(-4.)))
        .when(f.dim, |d| d.opacity(AWAY_OPACITY))
        .tooltip(native_tooltip(f.tip.into()))
        .when_some(f.on_click, |d, click| {
            d.cursor_pointer().on_click(move |_, _, cx| click(cx))
        })
        .children(halo)
        .child(
            div()
                .p(px(1.5))
                .rounded_full()
                .border_2()
                .border_color(f.color)
                .when(f.filled, |d| d.bg(f.color))
                .child(crate::components::avatar::avatar(&f.login, file, 20., t)),
        )
        .when(f.prompting, |d| d.child(claude_mark(t)))
        .into_any_element()
}

/// A presence avatar: tooltip and click follow them (UI-334).
fn follow_face(peers: &Entity<Peers>, project: &str, peer: &Peer, followed: Option<&str>, level: f32) -> Face {
    let following = followed == Some(peer.login.as_str());
    let tip = if following {
        format!("@{} · Stop following", peer.login)
    } else {
        format!("@{} · Follow", peer.login)
    };
    let (peers, project, them) = (peers.clone(), project.to_owned(), peer.clone());
    Face {
        login: peer.login.clone(),
        color: peer.color,
        tip,
        dim: false,
        filled: following,
        level,
        prompting: false,
        on_click: Some(Box::new(move |cx: &mut App| {
            peers.update(cx, |p, cx| p.toggle_follow(&project, &them, cx));
        })),
    }
}

/// A round icon button of the call's (UI-343, UI-345): `size` tall, with
/// room for a count after the icon.
fn call_button(
    id: &'static str,
    glyph: Icon,
    size: f32,
    color: Rgba,
    tip: String,
    t: Tokens,
) -> gpui::Stateful<gpui::Div> {
    let (hover, pressed) = (t.bg_hover, t.bg_pressed);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(3.))
        .h(px(size))
        .min_w(px(size))
        .px(px(3.))
        .rounded(px(5.))
        .font_family(fonts::UI)
        .text_size(TEXT_XS)
        .font_features(fonts::tabular())
        .text_color(color)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .tooltip(native_tooltip(tip.into()))
        .child(icon(glyph, 14., 2., color))
}

/// UI-345: Mute, a mic; red mic-off while muted.
fn mute_button(id: &'static str, size: f32, muted: bool, peers: &Entity<Peers>, t: Tokens) -> AnyElement {
    let (glyph, color, tip) = if muted {
        (Icon::MicOff, t.status_waiting, "Unmute")
    } else {
        (Icon::Mic, t.text_secondary, "Mute")
    };
    let peers = peers.clone();
    call_button(id, glyph, size, color, tip.to_owned(), t)
        .on_click(move |_, _, cx| peers.read(cx).toggle_mute())
        .into_any_element()
}

/// UI-349: `You’re muted` hanging 8px under a Mute button `size` tall,
/// centred under it, while `show`. It takes no clicks.
fn with_muted_hint(button: AnyElement, size: f32, show: bool, t: Tokens) -> AnyElement {
    if !show {
        return button;
    }
    let pill = div()
        .id("titlebar-call-muted")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(28.))
        .pl(px(9.))
        .pr(px(11.))
        .rounded(px(14.))
        .map(|d| frosted(d, rgba_mix(t.bg_elevated, 0.86), 20., 1.6))
        .shadow(t.md())
        .font_family(fonts::UI)
        .text_size(TEXT_SM)
        .text_color(t.text_primary)
        .whitespace_nowrap()
        .child(icon(Icon::MicOff, 13., 2., t.status_waiting))
        .child("You’re muted");
    // As wide as the button: the pill overflows it evenly on both sides.
    let hint = div()
        .absolute()
        .top(px(size + 8.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(pill);
    div()
        .relative()
        .flex_none()
        .child(button)
        .child(deferred(hint).with_priority(50))
        .into_any_element()
}

/// UI-345: Leave, a red phone.
fn leave_button(id: &'static str, size: f32, peers: &Entity<Peers>, t: Tokens) -> AnyElement {
    let peers = peers.clone();
    call_button(
        id,
        Icon::PhoneOff,
        size,
        t.status_waiting,
        "Leave the call".to_owned(),
        t,
    )
    .on_click(move |_, _, cx| peers.update(cx, Peers::leave_call))
    .into_any_element()
}

/// UI-343, UI-344: the headphones button, and Join's notice under it.
fn join_button(
    project: &str,
    button: JoinButton,
    notice: Option<CallNotice>,
    peers: &Entity<Peers>,
    cx: &App,
) -> AnyElement {
    let t = theme::tokens(cx);
    let glyph = if button.spinning {
        crate::board::overlays::spinner("titlebar-call-joining", 14., 2., t.text_secondary, cx)
    } else {
        icon(Icon::Headphones, 14., 2., t.text_secondary).into_any_element()
    };
    let (hover, pressed) = (t.bg_hover, t.bg_pressed);
    let join = {
        let (peers, project) = (peers.clone(), project.to_owned());
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            peers.update(cx, |p, cx| p.join_call(&project, cx));
        }
    };
    div()
        .relative()
        .flex_none()
        .child(
            div()
                .id("titlebar-call-join")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .h(px(22.))
                .min_w(px(22.))
                .px(px(3.))
                .rounded(px(5.))
                .font_family(fonts::UI)
                .text_size(TEXT_XS)
                .font_features(fonts::tabular())
                .text_color(t.text_secondary)
                .when(!button.enabled && !button.spinning, |d| d.opacity(0.45))
                .when(button.enabled, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(pressed))
                        .on_click(join)
                })
                .tooltip(native_tooltip(button.tip.into()))
                .child(glyph)
                .when(button.count > 0, |d| d.child(button.count.to_string())),
        )
        .when_some(notice, |d, notice| {
            d.child(deferred(notice_row(notice, peers, t)).with_priority(50))
        })
        .into_any_element()
}

/// UI-344: why Join didn't get in, hanging 8px under the headphones, right
/// edges lined up, in VOICE-040's look: the microphone refused comes with
/// VOICE-010's settings link.
fn notice_row(notice: CallNotice, peers: &Entity<Peers>, t: Tokens) -> impl IntoElement {
    let (hover, pressed) = (t.bg_hover, t.bg_pressed);
    let settings = notice.microphone.then(|| {
        let peers = peers.clone();
        div()
            .id("titlebar-call-settings")
            .flex()
            .flex_none()
            .items_center()
            .h(px(24.))
            .px(px(8.))
            .rounded(px(6.))
            .border(px(0.5))
            .border_color(t.border_strong)
            .bg(t.bg_elevated)
            .shadow(t.sm())
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
            .on_click(move |_, _, cx| {
                let nodus = peers.read(cx).nodus.clone();
                cx.spawn(async move |_| nodus.voice().open_microphone_settings().await)
                    .detach();
            })
            .child(nodus_voice::controller::MICROPHONE_SETTINGS_LABEL)
    });
    let dismiss = {
        let peers = peers.clone();
        div()
            .id("titlebar-call-dismiss")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(24.))
            .rounded_full()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
            .tooltip(native_tooltip("Dismiss".into()))
            .on_click(move |_, _, cx| peers.update(cx, Peers::dismiss_notice))
            .child(icon(Icon::X, 13., 2., t.text_secondary))
    };
    div()
        .id("titlebar-call-notice")
        .occlude()
        .absolute()
        .top(px(30.))
        .right_0()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(36.))
        .py(px(6.))
        .pr(px(6.))
        .pl(px(12.))
        .rounded(px(18.))
        .map(|d| frosted(d, rgba_mix(t.bg_elevated, 0.86), 20., 1.6))
        .shadow(t.md())
        .font_family(fonts::UI)
        .text_size(TEXT_SM)
        .text_color(t.text_primary)
        .whitespace_nowrap()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(Icon::CircleAlert, 14., 2., t.status_waiting))
        .child(notice.message)
        .children(settings)
        .child(dismiss)
}

/// UI-346: in a call away from its board (another board, or the grid):
/// `On call · <board>` with the loudest speaker's dot, Mute and Leave.
fn away_chip(
    call: &MyCall,
    board: &str,
    speaker: Option<(Hsla, f32)>,
    muted_hint: bool,
    peers: &Entity<Peers>,
    state: &Entity<AppState>,
    t: Tokens,
) -> AnyElement {
    let who = match speaker {
        Some((color, level)) => div()
            .relative()
            .size(px(8.))
            .flex_none()
            .rounded_full()
            .bg(color)
            .child(swell(8., level * 3., color.opacity(0.35)))
            .into_any_element(),
        None => icon(Icon::Headphones, 13., 2., t.text_secondary).into_any_element(),
    };
    let open = {
        let (state, project) = (state.clone(), call.project_id.clone());
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            state.update(cx, |s, cx| s.navigate(Route::Board(project.clone()), cx));
        }
    };
    div()
        .id("titlebar-call-chip")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(22.))
        .pl(px(7.))
        .pr(px(2.))
        .rounded(px(11.))
        .border_1()
        .border_color(t.border_strong)
        .font_family(fonts::UI)
        .text_size(TEXT_XS)
        .text_color(t.text_primary)
        .whitespace_nowrap()
        .child(who)
        .child(
            div()
                .id("titlebar-call-board")
                .cursor_pointer()
                .tooltip(native_tooltip(format!("You’re in {board}’s call · Open it").into()))
                .on_click(open)
                .child(format!("On call · {board}")),
        )
        .child(with_muted_hint(
            mute_button("titlebar-call-chip-mute", 18., call.muted, peers, t),
            // 8px under the chip, which holds the 18px button 2px in.
            20.,
            muted_hint,
            t,
        ))
        .child(leave_button("titlebar-call-chip-leave", 18., peers, t))
        .into_any_element()
}

/// A login's colour as presence draws it (SRV-181), for someone in the
/// call who isn't on the board.
fn login_color(login: &str) -> Hsla {
    color_of(nodus_domain::presence_color(login))
}

/// SRV-181, UI-343…UI-346: the people on the server board on show and its
/// call, for the title bar. Each person's avatar (their initial without
/// one) is ringed in their colour, and clicking one on the board follows
/// them (SRV-182), or stops. A board whose server has calls gets the
/// headphones button; in its call, Mute and Leave, the call's people
/// first with rings that swell with their voices, a hairline, then the
/// others. In a call elsewhere, a chip for it shows on every board and the
/// grid.
pub fn title_bar_people(state: &Entity<AppState>, cx: &mut App) -> Option<AnyElement> {
    let t = theme::tokens(cx);
    let s = state.read(cx);
    let project = s.route.project_id().map(str::to_owned);
    let server = s.route_project().and_then(|p| s.server_of(p)).cloned();
    let names: HashMap<String, String> = s.projects.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
    let call_server_login = |server_id: &str| {
        s.servers
            .iter()
            .find(|server| server.id == server_id)
            .and_then(|server| server.login.clone())
    };
    let peers = s.peers.clone();
    let read = peers.read(cx);
    let mine = read.my_call().cloned();
    let my_login = mine
        .as_ref()
        .and_then(|call| read.my_login.clone().or_else(|| call_server_login(&call.server_id)));
    let on_its_board = mine
        .as_ref()
        .is_some_and(|call| Some(&call.project_id) == project.as_ref());
    let mut parts: Vec<AnyElement> = Vec::new();

    // UI-346: the call, from anywhere but its board.
    if let Some(call) = mine.as_ref().filter(|_| !on_its_board) {
        let board = names
            .get(&call.project_id)
            .cloned()
            .unwrap_or_else(|| "another board".to_owned());
        let speaker = call
            .levels
            .iter()
            .filter(|(_, level)| *level > TALKING)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .and_then(|(slot, level)| {
                let person = read.call_people(&call.project_id).iter().find(|p| p.slot == *slot)?;
                Some((login_color(&person.login), *level))
            });
        parts.push(away_chip(call, &board, speaker, read.muted_hint(), &peers, state, t));
    }

    if let Some(project) = project {
        let people: Vec<Peer> = read.people(&project).into_iter().cloned().collect();
        let followed = read.following(&project).map(|f| f.login.clone());
        let in_call = mine
            .as_ref()
            .filter(|call| on_its_board && call.phase != CallPhase::Joining);
        let mut call_faces: Vec<Face> = Vec::new();
        let mut in_the_call: Vec<String> = Vec::new();
        if let Some(call) = in_call {
            parts.push(with_muted_hint(
                mute_button("titlebar-call-mute", 22., call.muted, &peers, t),
                22.,
                read.muted_hint(),
                t,
            ));
            parts.push(leave_button("titlebar-call-leave", 22., &peers, t));
            // UI-345: you first, your ring on what you send.
            if let Some(login) = &my_login {
                let reconnecting = read.reconnecting_long();
                let me = Face {
                    login: login.clone(),
                    color: login_color(login),
                    tip: if reconnecting {
                        format!("@{login} · You · Reconnecting…")
                    } else {
                        format!("@{login} · You")
                    },
                    dim: reconnecting,
                    filled: false,
                    level: call.me,
                    prompting: false,
                    on_click: None,
                };
                // UI-348: yours as the voice unit says it, before the server.
                call_faces.push(if call.prompting { me.talking_to_claude() } else { me });
                in_the_call.push(login.clone());
            }
            for person in read.call_people(&project) {
                if Some(person.slot) == call.slot || my_login.as_deref() == Some(person.login.as_str()) {
                    continue;
                }
                let level = call.level(person.slot);
                let here = people.iter().find(|p| p.login == person.login);
                let f = match here {
                    Some(peer) => follow_face(&peers, &project, peer, followed.as_deref(), level),
                    None => Face {
                        login: person.login.clone(),
                        color: login_color(&person.login),
                        tip: away_tip(person, &names),
                        dim: true,
                        filled: false,
                        level,
                        prompting: false,
                        on_click: None,
                    },
                };
                // UI-348: `@login · talking to Claude` on the board, the
                // away tip and the same elsewhere.
                call_faces.push(match (person.prompting, here) {
                    (false, _) => f,
                    (true, Some(_)) => Face {
                        tip: format!("@{}", person.login),
                        ..f
                    }
                    .talking_to_claude(),
                    (true, None) => f.talking_to_claude(),
                });
                in_the_call.push(person.login.clone());
            }
        } else if mine.is_none() || on_its_board {
            let button = join_button_state(
                server.as_ref(),
                read.call_people(&project),
                read.joining(&project),
                Platform::CURRENT.is_mac(),
            );
            if let Some(button) = button {
                parts.push(join_button(
                    &project,
                    button,
                    read.notice(&project).cloned(),
                    &peers,
                    cx,
                ));
            }
        }
        let others: Vec<&Peer> = people.iter().filter(|p| !in_the_call.contains(&p.login)).collect();
        let more = others.len().saturating_sub(AVATARS_SHOWN);
        let hairline = !call_faces.is_empty() && !others.is_empty();
        let other_faces: Vec<Face> = others
            .into_iter()
            .take(AVATARS_SHOWN)
            .map(|peer| follow_face(&peers, &project, peer, followed.as_deref(), 0.0))
            .collect();
        let call_avatars: Vec<AnyElement> = call_faces
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                let file = read.avatar(&f.login);
                face(("titlebar-call-peer", i), i == 0, f, file, t)
            })
            .collect();
        let other_avatars: Vec<AnyElement> = other_faces
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                let file = read.avatar(&f.login);
                face(("titlebar-peer", i), i == 0, f, file, t)
            })
            .collect();
        if !call_avatars.is_empty() || !other_avatars.is_empty() {
            parts.push(
                div()
                    .id("titlebar-people")
                    .flex()
                    .items_center()
                    .ml(px(4.))
                    .children(call_avatars)
                    // UI-345: the call's people, then the board's others.
                    .when(hairline, |d| {
                        d.child(div().w(px(1.)).h(px(14.)).mx(px(4.)).bg(t.border_strong))
                    })
                    .children(other_avatars)
                    .when(more > 0, |d| {
                        d.child(
                            div()
                                .ml(px(4.))
                                .text_size(TEXT_SM)
                                .text_color(t.text_secondary)
                                .child(format!("+{more}")),
                        )
                    })
                    .into_any_element(),
            );
        }
    }
    (!parts.is_empty()).then(|| {
        div()
            .id("titlebar-call")
            .flex()
            .items_center()
            .gap(px(4.))
            .children(parts)
            .into_any_element()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_glides_to_where_it_is_and_stops() {
        let start = Instant::now();
        let glide = Glide {
            from: BoardPoint { x: 0.0, y: 0.0 },
            to: BoardPoint { x: 100.0, y: 50.0 },
            since: start,
        };
        let (at, moving) = glide.at(start);
        assert!(moving && at == BoardPoint { x: 0.0, y: 0.0 });
        let (halfway, moving) = glide.at(start + GLIDE / 2);
        assert!(moving && halfway.x > 50.0 && halfway.x < 100.0);
        assert_eq!(glide.at(start + GLIDE), (BoardPoint { x: 100.0, y: 50.0 }, false));
    }

    #[test]
    fn reads_a_peers_colour() {
        assert_eq!(color_of("#0090ff"), gpui::rgb(0x0090ff).into());
        assert_eq!(color_of("nope"), gpui::rgb(0x8b8d98).into());
    }

    fn person(login: &str, slot: u8, board: Option<&str>) -> CallPerson {
        CallPerson {
            login: login.into(),
            device: format!("d-{login}"),
            slot,
            board: board.map(Into::into),
            prompting: false,
        }
    }

    fn my_call(project: &str, phase: CallPhase, slot: u8, levels: Vec<(u8, f32)>) -> MyCall {
        MyCall {
            server_id: "s".into(),
            project_id: project.into(),
            phase,
            slot: Some(slot),
            muted: true,
            prompting: false,
            talking_while_muted: None,
            me: 0.9,
            levels,
            device_error: None,
        }
    }

    #[test]
    fn glows_under_whoever_talks_in_your_call_on_its_board() {
        let people = [
            person("me", 0, Some("p")),
            person("ana", 1, Some("p")),
            person("ben", 2, None),
            person("cy", 3, Some("p")),
        ];
        // Ana and Ben talk, Cy barely: never you, whatever you send.
        let call = my_call("p", CallPhase::In, 0, vec![(1, 0.6), (2, 0.3), (3, 0.02)]);
        assert_eq!(
            talking_in(Some(&call), &people, "p"),
            [("ana".into(), "d-ana".into(), 0.6), ("ben".into(), "d-ben".into(), 0.3)]
        );
        // Reconnecting keeps the levels it has.
        let reconnecting = MyCall {
            phase: CallPhase::Reconnecting,
            ..call.clone()
        };
        assert_eq!(talking_in(Some(&reconnecting), &people, "p").len(), 2);
        // Not your call's board, joining, or no call: no glow.
        assert!(talking_in(Some(&call), &people, "other").is_empty());
        let joining = MyCall {
            phase: CallPhase::Joining,
            ..call
        };
        assert!(talking_in(Some(&joining), &people, "p").is_empty());
        assert!(talking_in(None, &people, "p").is_empty());
    }

    #[test]
    fn a_glow_grows_and_fades_in_with_the_voice() {
        let (quiet, quiet_alpha) = glow(0.1);
        let (loud, loud_alpha) = glow(1.0);
        assert!((quiet - 20.4).abs() < 1e-4, "{quiet}");
        assert!((loud - 42.0).abs() < 1e-4, "{loud}");
        assert!((quiet_alpha - GLOW_ALPHA / 2.).abs() < 1e-4);
        assert_eq!(loud_alpha, GLOW_ALPHA);
        assert_eq!(glow(3.0), glow(1.0));
    }

    fn server(calls: bool, state: ServerState) -> nodus_domain::ServerInfo {
        nodus_domain::ServerInfo {
            id: "s".into(),
            url: "http://box:7420".into(),
            name: "box".into(),
            state,
            version: Some("1.0.46".into()),
            error: None,
            login: Some("ana".into()),
            github_id: None,
            features: Vec::new(),
            calls,
        }
    }

    /// UI-343
    #[test]
    fn the_headphones_show_only_where_the_server_has_calls() {
        let people = [person("ben", 0, Some("p1")), person("cy", 1, None)];
        let calls = server(true, ServerState::Connected);
        assert_eq!(join_button_state(None, &people, false, true), None);
        let before = server(false, ServerState::Connected);
        assert_eq!(join_button_state(Some(&before), &people, false, true), None);
        let away = server(true, ServerState::Offline);
        assert_eq!(join_button_state(Some(&away), &people, false, true), None);

        let button = join_button_state(Some(&calls), &people, false, true).unwrap();
        assert_eq!(
            button,
            JoinButton {
                count: 2,
                tip: "Join the call · ben, cy".into(),
                enabled: true,
                spinning: false,
            }
        );
        let empty = join_button_state(Some(&calls), &[], false, true).unwrap();
        assert_eq!(
            (empty.count, empty.tip.as_str()),
            (0, "Join the call · nobody’s in it yet")
        );
        let joining = join_button_state(Some(&calls), &people, true, true).unwrap();
        assert!(joining.spinning && !joining.enabled && joining.tip == "Joining the call…");
        let full: Vec<CallPerson> = (0..8).map(|i| person(&format!("p{i}"), i, None)).collect();
        let full = join_button_state(Some(&calls), &full, false, true).unwrap();
        assert!(!full.enabled && full.tip == "This call is full: 8 people are in it");
        // Windows counts, but doesn't join.
        let windows = join_button_state(Some(&calls), &people, false, false).unwrap();
        assert_eq!((windows.count, windows.enabled), (2, false));
        assert_eq!(windows.tip, "Calls are on the Mac for now");
    }

    /// UI-345
    #[test]
    fn says_where_someone_away_is_in_the_call_from() {
        let names: HashMap<String, String> = [("p2".to_owned(), "tbike-api".to_owned())].into();
        assert_eq!(
            away_tip(&person("cy", 2, Some("p2")), &names),
            "@cy · in the call from tbike-api"
        );
        assert_eq!(
            away_tip(&person("cy", 2, Some("p9")), &names),
            "@cy · in the call from another board"
        );
        assert_eq!(
            away_tip(&person("cy", 2, None), &names),
            "@cy · in the call, not on a board"
        );
    }
}
