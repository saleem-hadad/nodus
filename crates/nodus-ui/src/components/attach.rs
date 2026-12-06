//! Pictures and files a message carries (16 CHAT-063…CHAT-072, 11
//! BAR-046…BAR-049): dropped from Finder or pasted, shown as chips over the
//! field until the message goes, which carries them as lines Claude reads
//! (`nodus_domain::attached_message`). The session composer
//! (`chat/attach.rs`) and the board's prompt bar (`board/overlays/bar`) each
//! hold an [`Attached`], take drops and pastes through [`Attaches`], and draw
//! [`chips`] over their field and [`drop_hint`] on it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClipboardEntry, Context, Div, ElementId, ExternalPaths, FontWeight, ImageSource,
    InteractiveElement, IntoElement, ObjectFit, ParentElement, RenderImage, Rgba, SharedString,
    StatefulInteractiveElement, Styled, StyledImage as _, Window, div, img, px,
};
use nodus_core::Nodus;
use nodus_domain::{Attaching, CaptureAttachment, MAX_ATTACHED};

use crate::components::icon::{Icon, icon};
use crate::components::tooltip::native_tooltip;
use crate::theme::tokens::{Tokens, rgba};

/// What's attached to a field's next message.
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

/// A field that takes attachments: where they're held, and where CHAT-066's
/// line about what was left out goes.
pub(crate) trait Attaches: Sized + 'static {
    fn attached(&mut self) -> &mut Attached;

    fn left_out(&mut self, notice: String, cx: &mut Context<'_, Self>);
}

fn admit<T: Attaches>(this: &mut T, came: Attaching, cx: &mut Context<'_, T>) {
    if let Some(notice) = this.attached().admit(came) {
        this.left_out(notice, cx);
    }
    cx.notify();
}

/// CHAT-064: files dropped, attached once they're read (off the UI
/// thread); the chips come then. False when none are paths.
pub(crate) fn attach_dropped<T: Attaches>(nodus: Nodus, paths: &[PathBuf], cx: &mut Context<'_, T>) -> bool {
    let paths: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|p| !p.is_empty())
        .collect();
    if paths.is_empty() {
        return false;
    }
    cx.spawn(async move |this, cx| {
        let came = nodus.capture().attach_dropped(paths).await;
        let _ = this.update(cx, |this, cx| admit(this, came, cx));
    })
    .detach();
    true
}

/// CHAT-065: ⌘V with files copied in Finder, or a picture, on the
/// clipboard attaches them; anything else pastes as text. True when it
/// attached.
pub(crate) fn attach_pasted<T: Attaches>(nodus: Nodus, cx: &mut Context<'_, T>) -> bool {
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
        return attach_dropped(nodus, &paths, cx);
    }
    if pictures.is_empty() {
        return false;
    }
    cx.spawn(async move |this, cx| {
        for bytes in pictures {
            let came = nodus.capture().attach_pasted(bytes).await;
            let _ = this.update(cx, |this, cx| admit(this, came, cx));
        }
    })
    .detach();
    true
}

/// CHAT-063: the chips over the field, in the order they came; `remove`
/// takes the n-th off. Their ids are `name`'s, numbered.
pub(crate) fn chips(
    attached: &mut Attached,
    name: &str,
    scale: f32,
    t: &Tokens,
    remove: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
) -> Option<Div> {
    if attached.is_empty() {
        return None;
    }
    let s = |v: f32| px(v * scale);
    let items = attached.items().to_vec();
    let mut row = div().flex().flex_wrap().gap(s(6.)).pt(s(2.));
    for (i, attachment) in items.iter().enumerate() {
        let remove = remove.clone();
        let remove = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| remove(i, window, cx);
        let (id, x_id) = (
            ElementId::named_usize(name.to_owned(), i),
            ElementId::named_usize(format!("{name}-x"), i),
        );
        let chip = match attachment {
            CaptureAttachment::Image(image) => {
                let thumb = (!image.thumb.is_empty())
                    .then(|| attached.thumb(&image.path, &image.thumb))
                    .flatten();
                let source = match thumb {
                    Some(thumb) => ImageSource::Render(thumb),
                    None => ImageSource::from(PathBuf::from(&image.path)),
                };
                picture_chip(id, source, &image.path, 48., scale, t)
                    .child(chip_x(x_id, true, scale, t).on_click(remove))
                    .into_any_element()
            }
            CaptureAttachment::File(file) => file_chip(id, &file.name, &file.path, scale, t)
                .child(chip_x(x_id, false, scale, t).on_click(remove))
                .into_any_element(),
            CaptureAttachment::Tab(_) | CaptureAttachment::Text(_) => continue,
        };
        row = row.child(chip);
    }
    Some(row)
}

/// A picture's chip: its thumbnail, square, rounded.
pub(crate) fn picture_chip(
    id: impl Into<ElementId>,
    source: ImageSource,
    path: &str,
    size: f32,
    scale: f32,
    t: &Tokens,
) -> gpui::Stateful<Div> {
    let (bg, faint) = (t.bg_sunken, t.text_tertiary);
    let fallback_size = 16. * scale;
    div()
        .id(id)
        .relative()
        .flex_none()
        .size(px(size * scale))
        .rounded(px(10. * scale))
        .overflow_hidden()
        .border_1()
        .border_color(t.border)
        .bg(bg)
        .tooltip(native_tooltip(SharedString::from(path.to_owned())))
        .child(
            // Rounded itself: the chip's clip is square.
            img(source)
                .size_full()
                .rounded(px(9. * scale))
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
    id: impl Into<ElementId>,
    name: &str,
    path: &str,
    scale: f32,
    t: &Tokens,
) -> gpui::Stateful<Div> {
    let s = |v: f32| px(v * scale);
    let folder = path.ends_with('/') || std::path::Path::new(path).is_dir();
    div()
        .id(id)
        .relative()
        .flex_none()
        .max_w(s(220.))
        .h(s(32.))
        .flex()
        .items_center()
        .gap(s(6.))
        .pl(s(9.))
        .pr(s(26.))
        .rounded(s(10.))
        .border_1()
        .border_color(t.border)
        .bg(t.bg_sunken)
        .text_size(s(12.))
        .text_color(t.text_primary)
        .tooltip(native_tooltip(SharedString::from(path.to_owned())))
        .child(div().flex_none().child(icon(
            if folder { Icon::FolderOpen } else { Icon::FileText },
            14. * scale,
            1.8,
            t.text_secondary,
        )))
        .child(div().min_w_0().truncate().child(SharedString::from(name.to_owned())))
}

/// A chip's ×: on a picture a dark disc in its corner; on a file, at its
/// end.
fn chip_x(id: ElementId, on_picture: bool, scale: f32, t: &Tokens) -> gpui::Stateful<Div> {
    let s = |v: f32| px(v * scale);
    let size = if on_picture { 18. } else { 20. };
    let fg = if on_picture {
        rgba(255, 255, 255, 1.)
    } else {
        t.text_tertiary
    };
    div()
        .id(id)
        .absolute()
        .top(s(if on_picture { 3. } else { 5. }))
        .right(s(if on_picture { 3. } else { 4. }))
        .size(s(size))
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
        // Pressing it is the ×'s, not the field's.
        .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(icon(Icon::X, (size - 8.) * scale, 2.2, fg))
}

/// CHAT-064: a field's `surface` while files are dragged over it, washed
/// with the accent (8% on the light theme, 16% on the dark).
pub(crate) fn drop_wash(surface: Rgba, t: &Tokens) -> Rgba {
    crate::theme::ai::lerp(surface, t.accent, if t.dark { 0.16 } else { 0.08 })
}

/// CHAT-064: over a field while files are dragged over `group`, the word
/// that it takes them, on `wash`, its corners `radius`.
pub(crate) fn drop_hint(group: SharedString, radius: f32, wash: Rgba, scale: f32, t: &Tokens) -> AnyElement {
    let accent = t.accent;
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .rounded(px(radius * scale))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6. * scale))
        .bg(wash)
        .text_size(px(13. * scale))
        .font_weight(FontWeight::MEDIUM)
        .text_color(accent)
        .opacity(0.)
        .group(SharedString::from(format!("{group}-hint")))
        .group_drag_over::<ExternalPaths>(group, |s| s.opacity(1.))
        .child(icon(Icon::Plus, 14. * scale, 2., accent))
        .child("Drop to attach")
        .into_any_element()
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
