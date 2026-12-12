//! The board's prompt bar (`Sidekick.tsx`, spec 11 BAR): what's typed or
//! said starts a session; `/view` and `/note` make those instead; with one
//! session selected it's sent into that session, and with more selected
//! they go to the new session as context, as do the rails mentioned with
//! `@` (BAR-043: the composer's picker and chips, `components::mention`),
//! and the pictures and files dropped on it or pasted (BAR-046: the
//! composer's chips, `components::attach`). This file holds its state and what it does; `view.rs` draws it,
//! `popovers.rs` the slash menu, the `@` picker and the colour picker. The
//! board's side (`submit_from_bar`, `bar_into`, `bar_context_count`) is in
//! `board/bar.rs`.

mod keys;
mod popovers;
mod text;
mod view;
mod voice;

use gpui::component::input::{InputEvent, TextareaState};
use gpui::{AppContext as _, Context, Entity, Focusable as _, Subscription, Window};
use nodus_board::compose::{SlashCommand, Target, match_commands, take_command};
use nodus_board::mention::{Composed, Mentionable};
use nodus_domain::{BoardSnapshot, FolderColor, js};

use crate::board::bar::Submission;
use crate::board::canvas::BoardCanvas;
use crate::board::layout::card_title;
use crate::components::attach::{self, Attached, Attaches, Destination};
use crate::components::mention::{MentionMenu, Mentions, content};
use crate::usage::{Feature, Via};

/// What's open above the pill: the slash menu with its commands and the
/// one highlighted, the `@` picker, or the colour picker.
#[derive(Clone, PartialEq)]
pub(crate) enum Popover {
    Menu(Vec<SlashCommand>, usize),
    /// BAR-043: the `@` picker's rows.
    Mention(Vec<Mentionable>),
    Picker,
    /// MODEL-020: the model menu.
    Model,
}

/// The bar's state, per board mount (BAR-041).
pub(crate) struct Bar {
    pub field: Option<Entity<TextareaState>>,
    /// BAR-005: spelling (the textarea's `spellCheck`).
    pub spell: Option<Entity<crate::components::spellcheck::Spellcheck>>,
    /// The field's text, as last seen.
    pub text: String,
    pub target: Option<Target>,
    /// BAR-022: yellow (`NOTE_COLOR`) each time the board mounts.
    pub color: FolderColor,
    pub focused: bool,
    /// The highlighted command while the slash menu is open.
    pub active: usize,
    /// Esc closed the slash menu; typing opens it again.
    pub menu_dismissed: bool,
    /// The `@` picker (BAR-043).
    pub mention: MentionMenu,
    /// The selected session the user chose not to send into.
    pub dropped: Option<String>,
    /// The `into` session last seen, to forget `dropped` when it changes.
    pub last_into: Option<String>,
    pub picking: bool,
    /// The colour picker's and the note swatch's boxes, as last drawn.
    pub picker_area: [Option<gpui::Bounds<gpui::Pixels>>; 2],
    /// The model menu is open (MODEL-020).
    pub model_open: bool,
    /// The model menu's and its chip's boxes, as last drawn.
    pub model_area: [Option<gpui::Bounds<gpui::Pixels>>; 2],
    /// The popover, sinking away once closed (MOTION-011).
    pub popover: crate::components::presence::Presence<Popover>,
    pub sending: bool,
    /// The board's `/` key asked for the keyboard, with `/` typed.
    pub focus_request: Option<Option<String>>,
    /// The bar's mic (spec 05's `voice::Mic`).
    pub mic: Option<Entity<crate::voice::Mic>>,
    /// What was said, waiting to land in the field.
    pub heard: Vec<String>,
    /// A submission went through: the field empties on the next frame.
    pub clear_pending: bool,
    /// The field's value is being set by the bar, not typed.
    setting: bool,
    pub placeholder: String,
    /// The mic's phase isn't idle (BAR-004), as of this frame.
    pub voice_busy: bool,
    /// The pictures and files the next session prompt carries (BAR-046).
    pub attached: Attached,
    /// The pill's box, as last drawn (for the driver's `bar`).
    pub pill_area: Option<gpui::Bounds<gpui::Pixels>>,
    _subscriptions: Vec<Subscription>,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            field: None,
            spell: None,
            text: String::new(),
            target: None,
            color: FolderColor::Yellow,
            focused: false,
            active: 0,
            menu_dismissed: false,
            mention: MentionMenu::default(),
            dropped: None,
            last_into: None,
            picking: false,
            picker_area: [None, None],
            model_open: false,
            model_area: [None, None],
            popover: Default::default(),
            sending: false,
            focus_request: None,
            mic: None,
            heard: Vec::new(),
            clear_pending: false,
            setting: false,
            placeholder: String::new(),
            voice_busy: false,
            attached: Attached::default(),
            pill_area: None,
            _subscriptions: Vec::new(),
        }
    }
}

/// What the bar shows for the session it sends into.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SendsInto {
    pub session_id: String,
    pub title: String,
}

/// BAR-043: the bar's field takes `@` mentions of the board's rails.
impl Mentions for BoardCanvas {
    fn mention_field(&self) -> Option<&Entity<TextareaState>> {
        self.overlays.bar.field.as_ref()
    }

    fn mention_menu(&mut self) -> &mut MentionMenu {
        &mut self.overlays.bar.mention
    }

    fn mention_board<'a>(&'a self, _: &'a gpui::App) -> Option<&'a BoardSnapshot> {
        self.board.as_ref()
    }
}

/// BAR-046: the bar's field takes pictures and files as the composer does;
/// what was left out (16 CHAT-066) shows as the toast.
impl Attaches for BoardCanvas {
    fn attached(&mut self) -> &mut Attached {
        &mut self.overlays.bar.attached
    }

    fn left_out(&mut self, notice: String, cx: &mut Context<'_, Self>) {
        self.show_toast(notice, cx);
    }
}

impl BoardCanvas {
    /// The field, made the first time the bar is drawn: 1 line growing to
    /// 5, then scrolling (BAR-005).
    pub(crate) fn bar_field(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Entity<TextareaState> {
        if let Some(field) = &self.overlays.bar.field {
            return field.clone();
        }
        // BAR-009: the field's own Return binding runs before `bar_key_down`
        // sees the key; submit_on_enter makes it pass plain Return on (to
        // send, or pick the menu's row) and keep ⇧Return as the newline.
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 5)
                .context_menu(false)
                .submit_on_enter(true)
        });
        let sub = cx.subscribe_in(&field, window, |this, field, e: &InputEvent, window, cx| match e {
            InputEvent::Change => {
                let value = field.read(cx).value().to_string();
                this.bar_changed(value, window, cx);
            }
            InputEvent::Focus => {
                this.overlays.bar.focused = true;
                cx.notify();
            }
            InputEvent::Blur => {
                // BAR-016: blurring resets the menu's dismissal.
                this.overlays.bar.focused = false;
                this.overlays.bar.menu_dismissed = false;
                cx.notify();
            }
            _ => {}
        });
        self.overlays.bar.field = Some(field.clone());
        self.overlays.bar.spell = Some(crate::components::spellcheck::spellcheck(&field, false, window, cx));
        self.overlays.bar._subscriptions.push(sub);
        field
    }

    /// BAR-018: an edit; `/view ` or `/note ` typed out becomes a token.
    fn bar_changed(&mut self, value: String, window: &mut Window, cx: &mut Context<'_, Self>) {
        let bar = &mut self.overlays.bar;
        if bar.setting {
            bar.text = value;
            return;
        }
        let typed = if bar.target.is_none() {
            take_command(&value)
        } else {
            None
        };
        match typed {
            Some((target, rest)) => {
                bar.target = Some(target);
                self.bar_set_text(rest, window, cx);
            }
            None => self.overlays.bar.text = value,
        }
        // BAR-015, BAR-016: every edit resets the highlight and reopens the menu.
        self.overlays.bar.active = 0;
        self.overlays.bar.menu_dismissed = false;
        // BAR-043: and the `@` picker, unless Esc closed it for this `@`.
        self.mention_changed(window, cx);
        cx.notify();
    }

    /// Sets the field's text from the bar, the caret at the end.
    pub(crate) fn bar_set_text(&mut self, text: String, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.bar_set_words(&Composed::plain(text), window, cx);
    }

    /// [`Self::bar_set_text`], its mentions as chips (BAR-045).
    pub(crate) fn bar_set_words(&mut self, words: &Composed, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.overlays.bar.text = words.text.clone();
        let Some(field) = self.overlays.bar.field.clone() else {
            return;
        };
        self.overlays.bar.setting = true;
        field.update(cx, |s, cx| {
            s.set_value(content(words), window, cx);
            let end = s.value().len();
            s.set_selected_range(end..end, cx);
        });
        self.overlays.bar.setting = false;
    }

    /// BAR-024, BAR-020: the session the bar sends into, unless dropped or
    /// a target is set.
    pub(crate) fn bar_sends_into(&self) -> Option<SendsInto> {
        let id = self.bar_into()?;
        let bar = &self.overlays.bar;
        if bar.target.is_some() || bar.dropped.as_ref() == Some(&id) {
            return None;
        }
        let card = self.cards().iter().find(|c| c.node.session_id == id)?;
        Some(SendsInto {
            title: card_title(card),
            session_id: id,
        })
    }

    /// BAR-020: a new or re-made selection is sent into again.
    pub(crate) fn bar_follow_into(&mut self) {
        let into = self.bar_into();
        if into != self.overlays.bar.last_into {
            self.overlays.bar.last_into = into;
            self.overlays.bar.dropped = None;
        }
    }

    /// BAR-014: the commands the slash menu offers now.
    pub(crate) fn bar_commands(&self) -> Vec<SlashCommand> {
        let bar = &self.overlays.bar;
        if bar.target.is_some() || bar.menu_dismissed || !bar.focused {
            return Vec::new();
        }
        match_commands(&bar.text)
    }

    /// BAR-004.
    pub(crate) fn bar_open(&self) -> bool {
        // `voice_busy` is the mic's phase not idle, as of this frame.
        let bar = &self.overlays.bar;
        bar.focused
            || !bar.text.is_empty()
            || bar.target.is_some()
            || self.bar_sends_into().is_some()
            || self.overlays.bar.voice_busy
            || self.bar_context_count() > 0
            || !bar.attached.is_empty()
    }

    /// BAR-046, BAR-049: where the bar's pictures and files go: read by path
    /// on a board on this computer, uploaded on send on a server's board
    /// that takes them (18 SRV-252).
    pub(crate) fn bar_destination(&self, cx: &gpui::App) -> Destination {
        Destination::of(self.state.read(cx), &self.project_id)
    }

    /// BAR-046: the bar takes pictures and files while it would start a
    /// session or send into one, where they can go (BAR-049).
    pub(crate) fn bar_takes_attachments(&self, cx: &gpui::App) -> bool {
        self.overlays.bar.target.is_none() && self.bar_destination(cx).takes()
    }

    /// BAR-046: files dropped on the bar, attached; the field takes the
    /// keyboard. On a server that takes none, the toast says so (BAR-049).
    pub(crate) fn bar_attach_dropped(
        &mut self,
        paths: &[std::path::PathBuf],
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.overlays.bar.target.is_some() {
            return;
        }
        let to = self.bar_destination(cx);
        if let Destination::Refused(why) = to {
            self.show_toast(why.to_owned(), cx);
            self.bar_focus_field(window, cx);
            return;
        }
        let nodus = self.state.read(cx).nodus.clone();
        if attach::attach_dropped(nodus, paths, to, cx) {
            // 29 USAGE-068.
            self.used(Feature::Attach, Via::Bar, None, cx);
            self.bar_focus_field(window, cx);
        }
    }

    /// BAR-046: ⌘V in the field with files or a picture on the clipboard
    /// attaches them; anything else pastes as text. True when it attached,
    /// or when a server that takes none was said to (BAR-049).
    pub(crate) fn bar_paste_attachments(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if self.overlays.bar.target.is_some() {
            return false;
        }
        let to = self.bar_destination(cx);
        if let Destination::Refused(why) = to {
            if !attach::clipboard_attaches(cx) {
                return false;
            }
            self.show_toast(why.to_owned(), cx);
            return true;
        }
        let nodus = self.state.read(cx).nodus.clone();
        let attached = attach::attach_pasted(nodus, to, cx);
        if attached {
            // 29 USAGE-068.
            self.used(Feature::Attach, Via::Bar, None, cx);
        }
        attached
    }

    /// The driver's `bar`: the prompt bar as last drawn, in points: its
    /// words, token, the session it sends into, whether it's open and has
    /// the keyboard, whether it takes attachments, its chips (BAR-046), the
    /// pill's box and the toast over it.
    pub(crate) fn bar_report(&self, cx: &gpui::App) -> serde_json::Value {
        let bar = &self.overlays.bar;
        let pill = bar.pill_area.map(|b| {
            serde_json::json!({
                "x": f32::from(b.origin.x), "y": f32::from(b.origin.y),
                "w": f32::from(b.size.width), "h": f32::from(b.size.height),
            })
        });
        serde_json::json!({
            "text": bar.text,
            "target": bar.target.map(|t| match t {
                Target::View => "view",
                Target::Note => "note",
            }),
            "into": self.bar_sends_into().map(|i| i.session_id),
            "open": self.bar_open(),
            "focused": bar.focused,
            "sending": bar.sending,
            "takes": self.bar_takes_attachments(cx),
            "attached": bar.attached.items(),
            "pill": pill,
            "toast": self.toast.as_ref().map(|t| t.message.clone()),
        })
    }

    /// BAR-046: a chip's × takes it off.
    pub(crate) fn bar_detach(&mut self, index: usize, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.overlays.bar.attached.remove(index);
        self.bar_focus_field(window, cx);
        cx.notify();
    }

    /// BAR-017: a command picked from the menu.
    pub(crate) fn bar_pick(&mut self, target: Target, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.overlays.bar.target = Some(target);
        self.bar_set_text(String::new(), window, cx);
        self.overlays.bar.active = 0;
        cx.notify();
    }

    /// BAR-019: a token's ×.
    pub(crate) fn bar_clear_target(&mut self, cx: &mut Context<'_, Self>) {
        self.overlays.bar.target = None;
        self.overlays.bar.picking = false;
        cx.notify();
    }

    pub(crate) fn bar_drop_into(&mut self, cx: &mut Context<'_, Self>) {
        self.overlays.bar.dropped = self.bar_sends_into().map(|i| i.session_id);
        cx.notify();
    }

    /// BAR-022: a press anywhere but the picker and its swatch closes it
    /// (seen before anything else handles it); MODEL-020: the model menu
    /// and its chip likewise.
    pub(crate) fn bar_outside_press(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<'_, Self>) {
        let bar = &mut self.overlays.bar;
        if bar.picking && !bar.picker_area.iter().flatten().any(|b| b.contains(&at)) {
            bar.picking = false;
            cx.notify();
        }
        if bar.model_open && !bar.model_area.iter().flatten().any(|b| b.contains(&at)) {
            bar.model_open = false;
            cx.notify();
        }
    }

    /// MODEL-020: what the bar's chip names: the model and effort of the
    /// session it sends into, else those it starts sessions on.
    pub(crate) fn bar_model_choice(&self, cx: &gpui::App) -> crate::model_menu::ModelChoice {
        if let Some(into) = self.bar_sends_into()
            && let Some(card) = self.cards().iter().find(|c| c.node.session_id == into.session_id)
        {
            return crate::model_menu::choice_of(card);
        }
        let settings = self.state.read(cx).settings.as_ref();
        crate::model_menu::ModelChoice {
            model: settings.and_then(nodus_domain::AppSettings::session_model),
            effort: settings.and_then(nodus_domain::AppSettings::session_effort),
            running: None,
        }
    }

    /// MODEL-021, MODEL-022: a pick from the bar's model menu switches the
    /// session it sends into, else is kept for the sessions it starts.
    pub(crate) fn bar_pick_model(
        &mut self,
        switch: nodus_domain::ModelSwitch,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        use nodus_domain::ModelSwitch;
        self.overlays.bar.model_open = false;
        self.bar_focus_field(window, cx);
        cx.notify();
        let Some(into) = self.bar_sends_into() else {
            let name = |s: Option<&'static str>| Some(s.unwrap_or_default().to_owned());
            let patch = match switch {
                ModelSwitch::Model(model) => nodus_domain::SettingsPatch {
                    session_model: name(model.map(nodus_domain::SessionModel::as_str)),
                    ..Default::default()
                },
                ModelSwitch::Effort(effort) => nodus_domain::SettingsPatch {
                    session_effort: name(effort.map(nodus_domain::SessionEffort::as_str)),
                    ..Default::default()
                },
            };
            self.state.update(cx, |s, cx| s.update_settings(patch, cx));
            return;
        };
        let waiting = self.cards().iter().any(|c| {
            c.node.session_id == into.session_id && c.live && c.status == nodus_domain::SessionStatus::Waiting
        });
        if waiting {
            self.show_toast("Claude is asking you something. Answer it, then switch.".to_owned(), cx);
            return;
        }
        let done = crate::model_menu::switch(&self.state, &self.project_id, &into.session_id, switch, Via::Bar, cx);
        cx.spawn(async move |this, cx| {
            if let Err(err) = done.await {
                let _ = this.update(cx, |c, cx| c.show_toast(format!("Couldn’t switch: {err}"), cx));
            }
        })
        .detach();
    }

    /// BAR-033: the board's `/`: the keyboard to the bar, with `/` typed
    /// when it's empty and no target is set.
    pub(crate) fn bar_focus_from_board(&mut self, start: Option<String>, cx: &mut Context<'_, Self>) {
        self.overlays.bar.focus_request = Some(start);
        cx.notify();
    }

    /// Applies a focus the board asked for, once drawn with a window.
    pub(crate) fn bar_take_focus_request(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(start) = self.overlays.bar.focus_request.take() else {
            return;
        };
        let Some(field) = self.overlays.bar.field.clone() else {
            return;
        };
        if let Some(start) = start
            && self.overlays.bar.text.is_empty()
            && self.overlays.bar.target.is_none()
        {
            // Typed, so the slash menu opens.
            self.bar_changed(start.clone(), window, cx);
            self.bar_set_text(start, window, cx);
        }
        field.update(cx, |s, cx| s.focus(window, cx));
        self.overlays.bar.focused = true;
        cx.notify();
    }

    /// Focuses the field (the pill's background, a picked colour).
    pub(crate) fn bar_focus_field(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(field) = &self.overlays.bar.field {
            let handle = field.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
    }

    /// BAR-009…BAR-012: Return. BAR-047: what's attached goes with a
    /// session's prompt, with no words too.
    pub(crate) fn bar_submit(&mut self, cx: &mut Context<'_, Self>) {
        let words = js::trim(&self.overlays.bar.text).to_owned();
        let menu_open = !self.bar_commands().is_empty();
        let target = self.overlays.bar.target;
        let attachments = match target {
            None => self.overlays.bar.attached.items().to_vec(),
            Some(_) => Vec::new(),
        };
        if (words.is_empty() && attachments.is_empty())
            || self.bar_phase(cx) != nodus_voice::controller::Phase::Idle
            || self.overlays.bar.sending
            || menu_open
        {
            return;
        }
        let carried = !attachments.is_empty();
        let submission = match target {
            Some(Target::View) => Submission::View { text: words },
            Some(Target::Note) => Submission::Note {
                text: words,
                color: self.overlays.bar.color,
            },
            // BAR-044: with the rails mentioned in the words.
            None => {
                let mentions = self.mention_composed(cx).mentions.into_iter().map(|(_, m)| m).collect();
                match self.bar_sends_into() {
                    Some(into) => Submission::Into {
                        session_id: into.session_id,
                        text: words,
                        mentions,
                        attachments,
                    },
                    None => Submission::Session {
                        text: words,
                        mentions,
                        attachments,
                    },
                }
            }
        };
        self.overlays.bar.sending = true;
        cx.notify();
        // 29 USAGE-080: by what it sends.
        self.used(Feature::BarSend, Via::Bar, Some(submission.kind()), cx);
        let done = self.submit_from_bar(submission, cx);
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |c, cx| {
                c.overlays.bar.sending = false;
                if done {
                    // BAR-012: the voice notice goes too.
                    if let Some(mic) = &c.overlays.bar.mic {
                        mic.read(cx).dismiss();
                    }
                    c.overlays.bar.target = None;
                    c.overlays.bar.picking = false;
                    c.overlays.bar.clear_pending = true;
                    // BAR-047: the chips went with it.
                    if carried {
                        c.overlays.bar.attached.take();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
