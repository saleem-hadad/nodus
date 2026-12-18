//! Who's on a server's board with you (spec 18): the peers the server last
//! said, their pointers gliding to where they are, the one you follow, and
//! the board's call as the core has it. The board draws them
//! (`board::presence`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{Context, Hsla, Task};
use nodus_core::{CallPhase, MICROPHONE_REFUSED, MyCall, Nodus};
use nodus_domain::{BoardPoint, CallPerson, CallRoster, Presence, Viewport};

/// How long a pointer takes to glide to where the server last said it is:
/// a little over the 50 ms between updates, so a moving pointer never stops.
pub const GLIDE: Duration = Duration::from_millis(90);
/// How often an idle viewer says it's still there; the server drops a peer
/// after 10 s without a frame.
pub const KEEPALIVE: Duration = Duration::from_secs(4);
/// How long the members are trusted for avatars before an unknown login
/// asks for them again.
pub const ASK_AGAIN: Duration = Duration::from_secs(60);
/// How long following takes to catch up with each move.
pub const FOLLOW_MS: f64 = 120.0;
/// Avatars the title bar shows before `+N`.
pub const AVATARS_SHOWN: usize = 5;
/// How long the call socket reconnects before your avatar dims (UI-346).
pub const DIM_RECONNECTING_AFTER: Duration = Duration::from_secs(1);
/// How long a join's failure with no action to take stays (VOICE-034).
pub const NOTICE_FOR: Duration = Duration::from_millis(4200);
/// How far a ring swells at full voice, and how strong its swell's colour
/// is (UI-345).
pub const SWELL: f32 = 4.0;
pub const SWELL_ALPHA: f32 = 0.45;
/// What someone away from the board shows at (UI-345).
pub const AWAY_OPACITY: f32 = 0.45;
/// Below this, nobody is talking, so the chip shows no speaker (UI-346).
pub const TALKING: f32 = 0.05;
/// The glow under a talker's pointer (BOARD-198): a soft disc this wide at
/// 0.6 of it, growing to 1.4 of it at full voice, in their colour at this
/// strength, blurred this much, centred this far from the tip. Faint, as
/// the board's ambient motion is.
pub const GLOW: f32 = 30.0;
pub const GLOW_ALPHA: f32 = 0.24;
pub const GLOW_BLUR: f32 = 6.0;
pub const GLOW_AT: (f32, f32) = (3.0, 5.0);
/// The glow fades in up to this level, so it comes and goes with the voice.
pub const GLOW_FULL_FROM: f32 = 0.2;
/// How long `You’re muted` stays once you've stopped talking (UI-349).
pub const MUTED_HINT_FOR: Duration = Duration::from_secs(2);

/// A pointer on its way from where it was drawn to where it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glide {
    pub from: BoardPoint,
    pub to: BoardPoint,
    pub since: Instant,
}

impl Glide {
    /// Where it's drawn at `now`, and whether it's still on its way.
    pub fn at(&self, now: Instant) -> (BoardPoint, bool) {
        let t = now.saturating_duration_since(self.since).as_secs_f64() / GLIDE.as_secs_f64();
        if t >= 1.0 {
            return (self.to, false);
        }
        // Ease out: quick to start, settling at the end.
        let e = 1.0 - (1.0 - t).powi(3);
        let mix = |a: f64, b: f64| a + (b - a) * e;
        (
            BoardPoint {
                x: mix(self.from.x, self.to.x),
                y: mix(self.from.y, self.to.y),
            },
            true,
        )
    }
}

/// Someone else on the board.
#[derive(Debug, Clone, PartialEq)]
pub struct Peer {
    pub login: String,
    pub device: String,
    pub color: Hsla,
    /// What they look at: the flow point at the centre of their canvas, and
    /// their zoom.
    pub view: Option<Viewport>,
    pub cursor: Option<Glide>,
}

impl Peer {
    /// Their pointer at `now`, and whether it's still gliding there.
    pub fn cursor_at(&self, now: Instant) -> Option<(BoardPoint, bool)> {
        self.cursor.map(|glide| glide.at(now))
    }
}

/// Whom this window follows (SRV-182).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Following {
    pub project: String,
    pub login: String,
    pub device: String,
}

/// The driver's answer to the microphone check (D11): `false` stands in for
/// macOS refusing it, so Join's notice (UI-344) can be seen without
/// changing the Mac's privacy settings.
pub struct MicrophoneStub(pub bool);

impl gpui::Global for MicrophoneStub {}

/// What Join last said (UI-344), under the headphones button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallNotice {
    pub project: String,
    pub message: String,
    /// The microphone isn't allowed: VOICE-010's settings link goes with it,
    /// and it stays until it's dismissed.
    pub microphone: bool,
}

/// Who's on the board on show, as the server last said.
pub struct Peers {
    pub nodus: Nodus,
    pub boards: HashMap<String, Vec<Peer>>,
    /// Avatars by login: none for someone without one, or not found yet.
    pub avatars: HashMap<String, Option<PathBuf>>,
    /// When each server's members were last asked for, for their avatars.
    pub asked: HashMap<String, Instant>,
    pub following: Option<Following>,
    /// Each server board's call, as its server last said (SRV-192), by
    /// project.
    pub calls: HashMap<String, Vec<CallPerson>>,
    /// This app's call, from the core (UI-344).
    pub mine: Option<MyCall>,
    /// The board whose Join was just pressed, until the core answers: the
    /// spinner starts on the press.
    pub pressed: Option<String>,
    /// Since when the call socket has been getting back in.
    pub reconnecting_since: Option<Instant>,
    pub dim_later: Option<Task<()>>,
    /// Your login in the call, kept while its roster leaves you out to
    /// reconnect.
    pub my_login: Option<String>,
    pub notice: Option<CallNotice>,
    pub notice_timer: Option<Task<()>>,
    /// UI-349: `You’re muted` shows under Mute, and what takes it away once
    /// the talking stops.
    pub muted_hint: bool,
    pub muted_hint_timer: Option<Task<()>>,
}

impl Peers {
    pub fn new(nodus: Nodus) -> Self {
        Self {
            nodus,
            boards: HashMap::new(),
            avatars: HashMap::new(),
            asked: HashMap::new(),
            following: None,
            calls: HashMap::new(),
            mine: None,
            pressed: None,
            reconnecting_since: None,
            dim_later: None,
            my_login: None,
            notice: None,
            notice_timer: None,
            muted_hint: false,
            muted_hint_timer: None,
        }
    }

    /// Who's in a board's call, in the order they joined (SRV-192).
    pub fn call_people(&self, project: &str) -> &[CallPerson] {
        self.calls.get(project).map_or(&[], Vec::as_slice)
    }

    /// This app's call, or the one it's joining (UI-344).
    pub fn my_call(&self) -> Option<&MyCall> {
        self.mine.as_ref()
    }

    /// Whether this app is joining `project`'s call: Join pressed, and not
    /// in yet.
    pub fn joining(&self, project: &str) -> bool {
        self.pressed.as_deref() == Some(project)
            || self
                .mine
                .as_ref()
                .is_some_and(|c| c.project_id == project && c.phase == CallPhase::Joining)
    }

    /// What Join last said on `project`'s board.
    pub fn notice(&self, project: &str) -> Option<&CallNotice> {
        self.notice.as_ref().filter(|n| n.project == project)
    }

    /// SRV-192: who's in a board's call now.
    pub fn heard_call(&mut self, roster: CallRoster, server: Option<&str>, cx: &mut Context<'_, Self>) {
        if let Some(server) = server {
            self.want_avatars(server, roster.people.iter().map(|p| p.login.as_str()), cx);
        }
        self.calls.insert(roster.project, roster.people);
        self.learn_my_login();
        cx.notify();
    }

    /// Boards whose server went away: their calls aren't known until it's back.
    pub fn forget_calls(&mut self, projects: &[String], cx: &mut Context<'_, Self>) {
        let before = self.calls.len();
        self.calls.retain(|project, _| !projects.contains(project));
        if self.calls.len() != before {
            cx.notify();
        }
    }

    /// The core's word on this app's call (UI-344…UI-346).
    pub fn set_my_call(&mut self, call: Option<MyCall>, cx: &mut Context<'_, Self>) {
        if self.mine == call {
            return;
        }
        let reconnecting = call.as_ref().is_some_and(|c| c.phase == CallPhase::Reconnecting);
        if !reconnecting {
            self.reconnecting_since = None;
            self.dim_later = None;
        } else if self.reconnecting_since.is_none() {
            self.reconnecting_since = Some(Instant::now());
            self.dim_later = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DIM_RECONNECTING_AFTER).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }));
        }
        if call.as_ref().map(|c| &c.project_id) != self.mine.as_ref().map(|c| &c.project_id) {
            self.my_login = None;
        }
        self.mine = call;
        self.learn_my_login();
        self.hint_muted_talk(cx);
        cx.notify();
    }

    /// UI-349: whether `You’re muted` shows under Mute.
    pub fn muted_hint(&self) -> bool {
        self.muted_hint
    }

    /// UI-349: talking muted, as the voice unit hears it (VOICE-057), shows
    /// the hint at once; it goes [`MUTED_HINT_FOR`] after the talking
    /// stops, or at once on unmuting or leaving.
    fn hint_muted_talk(&mut self, cx: &mut Context<'_, Self>) {
        let call = self.mine.as_ref();
        let muted = call.is_some_and(|c| c.muted);
        if muted && call.is_some_and(|c| c.talking_while_muted == Some(true)) {
            self.muted_hint = true;
            self.muted_hint_timer = None;
        } else if !muted {
            self.muted_hint = false;
            self.muted_hint_timer = None;
        } else if self.muted_hint && self.muted_hint_timer.is_none() {
            self.muted_hint_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(MUTED_HINT_FOR).await;
                let _ = this.update(cx, |peers, cx| {
                    peers.muted_hint = false;
                    peers.muted_hint_timer = None;
                    cx.notify();
                });
            }));
        }
    }

    /// Your login, from the call's roster by your slot.
    fn learn_my_login(&mut self) {
        let Some(call) = &self.mine else {
            return;
        };
        let Some(slot) = call.slot else {
            return;
        };
        if let Some(person) = self.call_people(&call.project_id).iter().find(|p| p.slot == slot) {
            self.my_login = Some(person.login.clone());
        }
    }

    /// Whether your avatar shows as reconnecting: the call socket has been
    /// getting back in for a second (UI-346).
    pub fn reconnecting_long(&self) -> bool {
        self.reconnecting_since
            .is_some_and(|since| since.elapsed() >= DIM_RECONNECTING_AFTER)
    }

    /// UI-344: Join pressed on `project`'s board.
    pub fn join_call(&mut self, project: &str, cx: &mut Context<'_, Self>) {
        self.notice = None;
        self.notice_timer = None;
        // The driver's stand-in for macOS saying no (D11).
        if cx.try_global::<MicrophoneStub>().is_some_and(|stub| !stub.0) {
            self.show_notice(project.to_owned(), MICROPHONE_REFUSED.to_owned(), cx);
            cx.notify();
            return;
        }
        self.pressed = Some(project.to_owned());
        cx.notify();
        let (nodus, project) = (self.nodus.clone(), project.to_owned());
        cx.spawn(async move |this, cx| {
            let joined = nodus.calls().join(&project).await;
            let _ = this.update(cx, |peers, cx| {
                if peers.pressed.as_deref() == Some(project.as_str()) {
                    peers.pressed = None;
                }
                match joined {
                    // 29 USAGE-157: once it's joined.
                    Ok(_) => {
                        let (feature, via) = (crate::usage::Feature::CallJoin, crate::usage::Via::Button);
                        crate::usage::used(&peers.nodus, Some(&project), feature, via, None);
                    }
                    Err(err) => peers.show_notice(project, err.message, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Why Join didn't get in, under the button; gone after 4.2 s unless
    /// it's the microphone (VOICE-034).
    fn show_notice(&mut self, project: String, message: String, cx: &mut Context<'_, Self>) {
        let microphone = message == MICROPHONE_REFUSED;
        self.notice = Some(CallNotice {
            project,
            message,
            microphone,
        });
        self.notice_timer = (!microphone).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(NOTICE_FOR).await;
                let _ = this.update(cx, |peers, cx| {
                    peers.notice = None;
                    cx.notify();
                });
            })
        });
    }

    pub fn dismiss_notice(&mut self, cx: &mut Context<'_, Self>) {
        if self.notice.take().is_some() {
            self.notice_timer = None;
            cx.notify();
        }
    }

    /// UI-345: Mute and Unmute.
    pub fn toggle_mute(&self) {
        if let Some(call) = &self.mine {
            self.nodus.calls().set_muted(!call.muted);
        }
    }

    /// UI-347: Leave.
    pub fn leave_call(&mut self, cx: &mut Context<'_, Self>) {
        self.nodus.calls().leave();
        self.pressed = None;
        cx.notify();
    }

    /// Everyone else on a board, each device once, in the order they came.
    pub fn on_board(&self, project: &str) -> &[Peer] {
        self.boards.get(project).map_or(&[], Vec::as_slice)
    }

    /// Everyone else on a board, each person once (their first device).
    pub fn people(&self, project: &str) -> Vec<&Peer> {
        let mut people: Vec<&Peer> = Vec::new();
        for peer in self.on_board(project) {
            if !people.iter().any(|p| p.login == peer.login) {
                people.push(peer);
            }
        }
        people
    }

    pub fn avatar(&self, login: &str) -> Option<PathBuf> {
        self.avatars.get(login).cloned().flatten()
    }

    /// Whom this window follows on `project`.
    pub fn following(&self, project: &str) -> Option<&Following> {
        self.following.as_ref().filter(|f| f.project == project)
    }

    /// Follows someone on `project`, or stops when it already did.
    pub fn toggle_follow(&mut self, project: &str, peer: &Peer, cx: &mut Context<'_, Self>) {
        let same = self
            .following(project)
            .is_some_and(|f| f.login == peer.login && f.device == peer.device);
        self.following = (!same).then(|| Following {
            project: project.to_owned(),
            login: peer.login.clone(),
            device: peer.device.clone(),
        });
        cx.notify();
    }

    /// Stops following; whether it was.
    pub fn unfollow(&mut self, cx: &mut Context<'_, Self>) -> bool {
        let was = self.following.take().is_some();
        if was {
            cx.notify();
        }
        was
    }

    /// The server's `ev:presence` for a board on show, from `server`.
    pub fn heard(&mut self, presence: Presence, server: Option<&str>, cx: &mut Context<'_, Self>) {
        let now = Instant::now();
        let before = self.boards.remove(&presence.project).unwrap_or_default();
        let peers: Vec<Peer> = presence
            .peers
            .into_iter()
            .map(|peer| {
                let was = before.iter().find(|p| p.login == peer.login && p.device == peer.device);
                // From where it's drawn now, unless it has just come onto the board.
                let cursor = peer.cursor.map(|to| match was.and_then(|p| p.cursor) {
                    Some(glide) if glide.to == to => glide,
                    Some(glide) => Glide {
                        from: glide.at(now).0,
                        to,
                        since: now,
                    },
                    None => Glide {
                        from: to,
                        to,
                        since: now,
                    },
                });
                Peer {
                    color: color_of(&peer.color),
                    login: peer.login,
                    device: peer.device,
                    view: peer.viewport,
                    cursor,
                }
            })
            .collect();
        // The one followed left.
        if self
            .following(&presence.project)
            .is_some_and(|f| !peers.iter().any(|p| p.login == f.login && p.device == f.device))
        {
            self.following = None;
        }
        if let Some(server) = server {
            self.want_avatars(server, peers.iter().map(|p| p.login.as_str()), cx);
        }
        self.boards.insert(presence.project, peers);
        cx.notify();
    }

    /// The boards left, or whose server went away: nobody there any more.
    pub fn forget(&mut self, projects: &[String], cx: &mut Context<'_, Self>) {
        let mut changed = false;
        for project in projects {
            changed |= self.boards.remove(project).is_some();
        }
        if self.following.as_ref().is_some_and(|f| projects.contains(&f.project)) {
            self.following = None;
            changed = true;
        }
        // UI-344: Join's notice goes with its board.
        if self.notice.as_ref().is_some_and(|n| projects.contains(&n.project)) {
            self.notice = None;
            self.notice_timer = None;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    /// Fetches the avatars of logins it hasn't seen, through the server's
    /// members and the core's avatar cache (SRV-045), as Settings → Servers
    /// shows them: for the people on a board, and the senders in a
    /// transcript (SRV-142).
    pub fn want_avatars<'a>(
        &mut self,
        server: &str,
        logins: impl IntoIterator<Item = &'a str>,
        cx: &mut Context<'_, Self>,
    ) {
        let unknown = logins.into_iter().any(|login| !self.avatars.contains_key(login));
        let recent = self.asked.get(server).is_some_and(|at| at.elapsed() < ASK_AGAIN);
        if !unknown || recent {
            return;
        }
        self.asked.insert(server.to_owned(), Instant::now());
        let (nodus, server) = (self.nodus.clone(), server.to_owned());
        cx.spawn(async move |this, cx| {
            let Ok(members) = nodus.servers().members(&server).await else {
                return;
            };
            for member in members {
                let file = match &member.avatar_url {
                    Some(url) => nodus.servers().avatar(url).await,
                    None => None,
                };
                let ok = this.update(cx, |peers, cx| {
                    peers.avatars.insert(member.login, file);
                    cx.notify();
                });
                if ok.is_err() {
                    return;
                }
            }
        })
        .detach();
    }
}

/// `#rrggbb` as a colour; grey when it isn't one.
pub fn color_of(hex: &str) -> Hsla {
    hex.strip_prefix('#')
        .filter(|h| h.len() == 6)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .map_or_else(|| gpui::rgb(0x8b_8d_98).into(), |rgb| gpui::rgb(rgb).into())
}

/// What this window last told the server, and what keeps it told.
#[derive(Default)]
pub struct PresenceOut {
    pub last: Option<(Option<BoardPoint>, Option<Viewport>)>,
    pub sent_at: Option<Instant>,
    pub pending: Option<Task<()>>,
    pub keepalive: Option<Task<()>>,
    pub left: Option<Leave>,
    /// The view of the one followed this window last flew to.
    pub followed: Option<Viewport>,
    /// The viewport is moving because it follows someone, not because
    /// this person moved it.
    pub following_moves: bool,
}

/// Takes this window off the board when the board goes.
pub struct Leave {
    pub nodus: Nodus,
    pub project_id: String,
}

impl Drop for Leave {
    fn drop(&mut self) {
        self.nodus.board().leave(&self.project_id);
    }
}
