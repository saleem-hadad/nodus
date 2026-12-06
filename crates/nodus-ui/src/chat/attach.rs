//! Pictures and files in the composer (CHAT-063…CHAT-072): dropped from
//! Finder on the chat or the composer, or pasted; shown as chips over the
//! field until the message goes, which carries them as lines Claude reads
//! (`nodus_domain::attached_message`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardEntry, Context, ImageSource, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    RenderImage, SharedString, StatefulInteractiveElement, Styled, StyledImage as _, Window, div, img,
};
use nodus_board::mention::Composed;
use nodus_domain::{Attaching, CaptureAttachment, MAX_ATTACHED};

use super::view::ChatView;
use crate::components::icon::{Icon, icon};
use crate::components::tooltip::native_tooltip;
use crate::theme::tokens::{Tokens, rgba};

/// What's attached to the composer's next message.
#[derive(Debug, Default)]
pub(crate) struct Attached {
    items: Vec<CaptureAttachment>,
    /// Their thumbnails, decoded once, by path.
    thumbs: HashMap<String, Option<Arc<RenderImage>>>,
}

impl Attached {
    pub(crate) fn items(&self) -> &[CaptureAttachment] {
        &self.items
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// CHAT-066: takes what came, as many as there's room for. A file
    /// already attached isn't attached again. Says what was left out.
    pub(crate) fn admit(&mut self, came: Attaching) -> Option<String> {
        let mut left_out = 0;
        for attachment in came.attachments {
            let again = match &attachment {
                CaptureAttachment::File(file) => self
                    .items
                    .iter()
                    .any(|a| matches!(a, CaptureAttachment::File(f) if f.path == file.path)),
                _ => false,
            };
            if again {
                continue;
            }
            if self.items.len() >= MAX_ATTACHED {
                left_out += 1;
                continue;
            }
            self.items.push(attachment);
        }
        left_out_notice(&came.too_big, left_out)
    }

    /// CHAT-063: a chip's ×.
    pub(crate) fn remove(&mut self, index: usize) -> Option<CaptureAttachment> {
        (index < self.items.len()).then(|| self.items.remove(index))
    }

    /// CHAT-067: what goes with the message, leaving none.
    pub(crate) fn take(&mut self) -> Vec<CaptureAttachment> {
        self.thumbs.clear();
        std::mem::take(&mut self.items)
    }

    /// An image's thumbnail as attached (a data URL), decoded once.
    fn thumb(&mut self, path: &str, url: &str) -> Option<Arc<RenderImage>> {
        self.thumbs
            .entry(path.to_owned())
            .or_insert_with(|| crate::capture::panel::decode_thumb(url))
            .clone()
    }
}

/// CHAT-066's words for what didn't come along.
fn left_out_notice(too_big: &[String], left_out: usize) -> Option<String> {
    let mut parts = Vec::new();
    match too_big {
        [] => {}
        [one] => parts.push(format!("{one} is over 20 MB, too big to attach.")),
        many => parts.push(format!("{} pictures are over 20 MB, too big to attach.", many.len())),
    }
    if left_out > 0 {
        let left = if left_out == 1 {
            "1 was".to_owned()
        } else {
            format!("{left_out} were")
        };
        parts.push(format!(
            "A message takes up to {MAX_ATTACHED} attachments, so {left} left out."
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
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
    /// CHAT-072: only a session on this computer takes attachments: a
    /// server's Claude couldn't read the paths.
    pub(crate) fn takes_attachments(&self) -> bool {
        !self.remote
    }

    /// The chat's group, which a drag of files over it lights the composer by
    /// (CHAT-064).
    pub(crate) fn drop_group(&self, cx: &Context<'_, Self>) -> SharedString {
        SharedString::from(format!("chat-drop-{}", cx.entity_id()))
    }

    /// CHAT-064: files dropped on the chat or the composer.
    pub(crate) fn attach_dropped(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.takes_attachments() {
            return;
        }
        let paths: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .filter(|p| !p.is_empty())
            .collect();
        if paths.is_empty() {
            return;
        }
        let nodus = self.state.read(cx).nodus.clone();
        cx.spawn(async move |this, cx| {
            let came = nodus.capture().attach_dropped(paths).await;
            let _ = this.update(cx, |this, cx| this.admit(came, cx));
        })
        .detach();
        self.focus_composer(window, cx);
    }

    /// CHAT-065: ⌘V with files copied in Finder, or a picture, on the
    /// clipboard attaches them; anything else pastes as text. True when it
    /// attached.
    pub(crate) fn paste_attachments(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        if !self.takes_attachments() {
            return false;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let mut paths = Vec::new();
        let mut pictures = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::ExternalPaths(dropped) => paths.extend(dropped.paths().iter().cloned()),
                ClipboardEntry::Image(image) => pictures.push(image.bytes.clone()),
                ClipboardEntry::String(_) => {}
            }
        }
        if !paths.is_empty() {
            self.attach_dropped(&paths, window, cx);
            return true;
        }
        if pictures.is_empty() {
            return false;
        }
        let nodus = self.state.read(cx).nodus.clone();
        cx.spawn(async move |this, cx| {
            for bytes in pictures {
                let came = nodus.capture().attach_pasted(bytes).await;
                let _ = this.update(cx, |this, cx| this.admit(came, cx));
            }
        })
        .detach();
        true
    }

    fn admit(&mut self, came: Attaching, cx: &mut Context<'_, Self>) {
        if let Some(notice) = self.attached.admit(came) {
            self.error = Some(notice);
        }
        cx.notify();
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
                too_big: Vec::new(),
            };
            if let Some(notice) = self.attached.admit(came) {
                self.error = Some(notice);
            }
        }
        Composed::from_message(words)
    }

    /// CHAT-063: the chips over the field, in the order they came.
    pub(crate) fn render_attached(&mut self, t: &Tokens, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        if self.attached.is_empty() {
            return None;
        }
        let me = cx.entity().downgrade();
        let items = self.attached.items().to_vec();
        let mut row = div().flex().flex_wrap().gap(self.px(6.)).pt(self.px(2.));
        for (i, attachment) in items.iter().enumerate() {
            let me = me.clone();
            let remove = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                let _ = me.update(cx, |this, cx| this.detach(i, window, cx));
            };
            let chip = match attachment {
                CaptureAttachment::Image(image) => {
                    let thumb = (!image.thumb.is_empty())
                        .then(|| self.attached.thumb(&image.path, &image.thumb))
                        .flatten();
                    let source = match thumb {
                        Some(thumb) => ImageSource::Render(thumb),
                        None => ImageSource::from(PathBuf::from(&image.path)),
                    };
                    self.picture_chip(("chat-attached", i), source, &image.path, 48., t)
                        .child(self.chip_x(("chat-attached-x", i), true, t).on_click(remove))
                        .into_any_element()
                }
                CaptureAttachment::File(file) => self
                    .file_chip(("chat-attached", i), &file.name, &file.path, t)
                    .child(self.chip_x(("chat-attached-x", i), false, t).on_click(remove))
                    .into_any_element(),
                CaptureAttachment::Tab(_) | CaptureAttachment::Text(_) => continue,
            };
            row = row.child(chip);
        }
        Some(row.into_any_element())
    }

    /// A picture's chip: its thumbnail, square, rounded.
    pub(crate) fn picture_chip(
        &self,
        id: impl Into<gpui::ElementId>,
        source: ImageSource,
        path: &str,
        size: f32,
        t: &Tokens,
    ) -> gpui::Stateful<gpui::Div> {
        let (bg, faint) = (t.bg_sunken, t.text_tertiary);
        let fallback_size = 16. * self.scale;
        div()
            .id(id)
            .relative()
            .flex_none()
            .size(self.px(size))
            .rounded(self.px(10.))
            .overflow_hidden()
            .border_1()
            .border_color(t.border)
            .bg(bg)
            .tooltip(native_tooltip(SharedString::from(path.to_owned())))
            .child(
                img(source)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(move || {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::Frame, fallback_size, 1.6, faint))
                            .into_any_element()
                    }),
            )
    }

    /// A file's chip: its icon and name.
    pub(crate) fn file_chip(
        &self,
        id: impl Into<gpui::ElementId>,
        name: &str,
        path: &str,
        t: &Tokens,
    ) -> gpui::Stateful<gpui::Div> {
        let folder = path.ends_with('/') || std::path::Path::new(path).is_dir();
        div()
            .id(id)
            .relative()
            .flex_none()
            .max_w(self.px(220.))
            .h(self.px(32.))
            .flex()
            .items_center()
            .gap(self.px(6.))
            .pl(self.px(9.))
            .pr(self.px(26.))
            .rounded(self.px(10.))
            .border_1()
            .border_color(t.border)
            .bg(t.bg_sunken)
            .text_size(self.px(12.))
            .text_color(t.text_primary)
            .tooltip(native_tooltip(SharedString::from(path.to_owned())))
            .child(div().flex_none().child(icon(
                if folder { Icon::FolderOpen } else { Icon::FileText },
                14. * self.scale,
                1.8,
                t.text_secondary,
            )))
            .child(div().min_w_0().truncate().child(SharedString::from(name.to_owned())))
    }

    /// A chip's ×: on a picture a dark disc in its corner; on a file, at
    /// its end.
    fn chip_x(&self, id: impl Into<gpui::ElementId>, on_picture: bool, t: &Tokens) -> gpui::Stateful<gpui::Div> {
        let size = if on_picture { 18. } else { 20. };
        let fg = if on_picture {
            rgba(255, 255, 255, 1.)
        } else {
            t.text_tertiary
        };
        div()
            .id(id)
            .absolute()
            .top(self.px(if on_picture { 3. } else { 5. }))
            .right(self.px(if on_picture { 3. } else { 4. }))
            .size(self.px(size))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(on_picture, |d| {
                d.bg(rgba(0, 0, 0, 0.55)).hover(|d| d.bg(rgba(0, 0, 0, 0.75)))
            })
            .when(!on_picture, |d| d.hover(|d| d.bg(t.bg_hover)))
            .tooltip(native_tooltip("Remove".into()))
            // Pressing it is the ×'s, not the chat's.
            .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(icon(Icon::X, (size - 8.) * self.scale, 2.2, fg))
    }
}

#[cfg(test)]
mod tests {
    use nodus_domain::{FileAttachment, ImageAttachment};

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

    fn came(attachments: Vec<CaptureAttachment>) -> Attaching {
        Attaching {
            attachments,
            too_big: Vec::new(),
        }
    }

    /// CHAT-064, CHAT-065: dropped files and pictures, and pasted pictures,
    /// become chips in the order they came; a file dropped twice is one chip.
    #[test]
    fn chat_064_what_comes_is_attached_in_order() {
        let mut attached = Attached::default();
        assert_eq!(attached.admit(came(vec![image("/c/1.png"), file("/r.pdf")])), None);
        assert_eq!(attached.admit(came(vec![file("/r.pdf"), image("/c/2.png")])), None);
        assert_eq!(attached.items(), [image("/c/1.png"), file("/r.pdf"), image("/c/2.png")]);
    }

    /// CHAT-063: × takes that chip off.
    #[test]
    fn chat_063_removing_a_chip() {
        let mut attached = Attached::default();
        attached.admit(came(vec![image("/c/1.png"), file("/r.pdf"), file("/s.txt")]));
        assert_eq!(attached.remove(1), Some(file("/r.pdf")));
        assert_eq!(attached.items(), [image("/c/1.png"), file("/s.txt")]);
        assert_eq!(attached.remove(5), None);
        assert_eq!(attached.take(), vec![image("/c/1.png"), file("/s.txt")]);
        assert!(attached.is_empty());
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

    /// CHAT-066: up to 10 a message; pictures over 20 MB don't come; both
    /// say so.
    #[test]
    fn chat_066_the_limits_say_what_was_left_out() {
        let mut attached = Attached::default();
        let nine: Vec<CaptureAttachment> = (0..9).map(|n| file(&format!("/f{n}"))).collect();
        assert_eq!(attached.admit(came(nine)), None);
        let notice = attached.admit(came(vec![file("/a"), file("/b"), file("/c")]));
        assert_eq!(attached.items().len(), MAX_ATTACHED);
        assert_eq!(
            notice.as_deref(),
            Some("A message takes up to 10 attachments, so 2 were left out.")
        );
        assert_eq!(
            attached.admit(came(vec![file("/d")])).as_deref(),
            Some("A message takes up to 10 attachments, so 1 was left out.")
        );
        let big = Attaching {
            attachments: Vec::new(),
            too_big: vec!["huge.png".into()],
        };
        assert_eq!(
            Attached::default().admit(big).as_deref(),
            Some("huge.png is over 20 MB, too big to attach.")
        );
        assert_eq!(
            left_out_notice(&["a.png".into(), "b.png".into()], 3).as_deref(),
            Some(
                "2 pictures are over 20 MB, too big to attach. A message takes up to 10 attachments, so 3 were left out."
            )
        );
    }
}
