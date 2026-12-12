//! Pictures and files in the composer (CHAT-063…CHAT-072): dropped from
//! Finder on the chat or the composer, or pasted; shown as chips over the
//! field until the message goes, which carries them as lines Claude reads
//! (`nodus_domain::attached_message`). What the bottom bar shares with it
//! (the chips, the drop and the paste) is `components::attach`.

use std::path::PathBuf;

use gpui::{AnyElement, Context, IntoElement, SharedString, Window};
use nodus_board::mention::Composed;
use nodus_domain::Attaching;

use super::view::ChatView;
use crate::components::attach::{self as attach, Attached, Attaches, Destination};
use crate::theme::tokens::Tokens;
use crate::usage::Feature;

/// The composer's attachments; what was left out shows on the line over it.
impl Attaches for ChatView {
    fn attached(&mut self) -> &mut Attached {
        &mut self.attached
    }

    fn left_out(&mut self, notice: String, _: &mut Context<'_, Self>) {
        self.error = Some(notice);
    }
}

/// CHAT-071: a queued or sent message on one line: its words as typed, then
/// what it carries (`· 1 image, 2 files`).
pub(crate) fn one_line(message: &str) -> String {
    let (words, attachments) = nodus_domain::split_attached(message);
    let words = Composed::shown(words).replace('\n', " ");
    let carried = nodus_domain::carried_words(&attachments);
    match (words.trim().is_empty(), carried.is_empty()) {
        (_, true) => words,
        (true, false) => carried,
        (false, false) => format!("{words} · {carried}"),
    }
}

impl ChatView {
    /// CHAT-072, 18 SRV-252: where what's attached goes: read by path here,
    /// or uploaded to the board's server when it takes them.
    pub(crate) fn destination(&self, cx: &gpui::App) -> Destination {
        Destination::of(self.state.read(cx), &self.project_id)
    }

    /// CHAT-072: a session on this computer takes attachments, and one on
    /// a server that takes them (SRV-252).
    pub(crate) fn takes_attachments(&self, cx: &gpui::App) -> bool {
        self.destination(cx).takes()
    }

    /// The chat's group, which a drag of files over it lights the composer by
    /// (CHAT-064).
    pub(crate) fn drop_group(&self, cx: &Context<'_, Self>) -> SharedString {
        SharedString::from(format!("chat-drop-{}", cx.entity_id()))
    }

    /// CHAT-064: files dropped on the chat or the composer. On a server
    /// that takes none, the line over the composer says so (SRV-252), and
    /// the field takes the keyboard for the words.
    pub(crate) fn attach_dropped(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<'_, Self>) {
        let to = self.destination(cx);
        if let Destination::Refused(why) = to {
            self.error = Some(why.to_owned());
            self.focus_composer(window, cx);
            cx.notify();
            return;
        }
        let nodus = self.state.read(cx).nodus.clone();
        if attach::attach_dropped(nodus, paths, to, cx) {
            // 29 USAGE-068.
            self.used(Feature::Attach, cx);
            self.focus_composer(window, cx);
        }
    }

    /// CHAT-065: ⌘V with files or a picture on the clipboard attaches them;
    /// anything else pastes as text. True when it attached, or when a
    /// server that takes none was said to (SRV-252).
    pub(crate) fn paste_attachments(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let to = self.destination(cx);
        if let Destination::Refused(why) = to {
            if !attach::clipboard_attaches(cx) {
                return false;
            }
            self.error = Some(why.to_owned());
            cx.notify();
            return true;
        }
        let nodus = self.state.read(cx).nodus.clone();
        let attached = attach::attach_pasted(nodus, to, cx);
        if attached {
            // 29 USAGE-068.
            self.used(Feature::Attach, cx);
        }
        attached
    }

    /// CHAT-063: a chip's × takes it off.
    pub(crate) fn detach(&mut self, index: usize, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.attached.remove(index);
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// CHAT-070: a message given back to the composer (edited from the
    /// queue, left by a session that stopped, held while Claude asks
    /// something) brings its attachments back as chips; its words come back.
    pub(crate) fn give_back(&mut self, message: &str) -> Composed {
        let (words, attachments) = nodus_domain::split_attached(message);
        if !attachments.is_empty() {
            let came = Attaching {
                attachments,
                ..Attaching::default()
            };
            if let Some(notice) = self.attached.admit(came) {
                self.error = Some(notice);
            }
        }
        Composed::from_message(words)
    }

    /// CHAT-063: the chips over the field, in the order they came.
    pub(crate) fn render_attached(&mut self, t: &Tokens, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let me = cx.entity().downgrade();
        let remove = move |i: usize, window: &mut Window, cx: &mut gpui::App| {
            let _ = me.update(cx, |this, cx| this.detach(i, window, cx));
        };
        attach::chips(&mut self.attached, "chat-attached", self.scale, t, remove).map(IntoElement::into_any_element)
    }
}

#[cfg(test)]
mod tests {
    use nodus_domain::{CaptureAttachment, FileAttachment, ImageAttachment};

    use super::*;

    fn file(path: &str) -> CaptureAttachment {
        CaptureAttachment::File(FileAttachment {
            path: path.into(),
            name: path.rsplit('/').next().unwrap().into(),
            size: 1,
        })
    }

    fn image(path: &str) -> CaptureAttachment {
        CaptureAttachment::Image(ImageAttachment {
            path: path.into(),
            thumb: String::new(),
            copied: None,
        })
    }

    /// CHAT-071
    #[test]
    fn chat_071_a_queued_message_on_one_line_says_what_it_carries() {
        let message = nodus_domain::attached_message("Fix\nit", &[image("/c/1.png"), file("/r.pdf"), file("/s")]);
        assert_eq!(one_line(&message), "Fix it · 1 image, 2 files");
        assert_eq!(
            one_line(&nodus_domain::attached_message("", &[image("/c/1.png")])),
            "1 image"
        );
        assert_eq!(one_line("Fix it"), "Fix it");
    }
}
