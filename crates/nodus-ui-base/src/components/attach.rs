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
use nodus_domain::{Attaching, CaptureAttachment, FEATURE_ATTACHMENTS, MAX_ATTACHED};

use crate::components::icon::{Icon, icon};
use crate::components::tooltip::native_tooltip;
use crate::state::AppState;
use crate::theme::tokens::{Tokens, rgba};

/// What's attached to a field's next message.
#[derive(Debug, Default)]
pub struct Attached {
    items: Vec<CaptureAttachment>,
    /// Their thumbnails, decoded once, by path.
    thumbs: HashMap<String, Option<Arc<RenderImage>>>,
}

impl Attached {
    pub fn items(&self) -> &[CaptureAttachment] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// CHAT-066: takes what came, as many as there's room for. A file
    /// already attached isn't attached again. Says what was left out.
    pub fn admit(&mut self, came: Attaching) -> Option<String> {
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
        let notices = [
            server_notice(&came.folders, &came.too_big_to_send),
            left_out_notice(&came.too_big, left_out),
        ];
        let notices: Vec<String> = notices.into_iter().flatten().collect();
        (!notices.is_empty()).then(|| notices.join(" "))
    }

    /// CHAT-063: a chip's ×.
    pub fn remove(&mut self, index: usize) -> Option<CaptureAttachment> {
        (index < self.items.len()).then(|| self.items.remove(index))
    }

    /// CHAT-067: what goes with the message, leaving none.
    pub fn take(&mut self) -> Vec<CaptureAttachment> {
        self.thumbs.clear();
        std::mem::take(&mut self.items)
    }

    /// An image's thumbnail as attached (a data URL), decoded once.
    fn thumb(&mut self, path: &str, url: &str) -> Option<Arc<RenderImage>> {
        self.thumbs
            .entry(path.to_owned())
            .or_insert_with(|| decode_thumb(url))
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

/// 18 SRV-253's words for what can't go to a server.
fn server_notice(folders: &[String], too_big: &[String]) -> Option<String> {
    let mut parts = Vec::new();
    match folders {
        [] => {}
        [one] => parts.push(format!("Folders can’t go to a server, so {one} was left out.")),
        many => parts.push(format!(
            "Folders can’t go to a server, so {} were left out.",
            many.len()
        )),
    }
    match too_big {
        [] => {}
        [one] => parts.push(format!("{one} is over 50 MB, too big to send to a server.")),
        many => parts.push(format!(
            "{} files are over 50 MB, too big to send to a server.",
            many.len()
        )),
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Where a field's pictures and files go (18 SRV-252): a session on this
/// computer reads them by path; a server's gets them uploaded on send
/// (SRV-253), when its hello says `attachments`. Otherwise the field takes
/// none, and says why when some come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    Here,
    Server,
    Refused(&'static str),
}

impl Destination {
    /// For a session on `project_id`'s board.
    pub fn of(state: &AppState, project_id: &str) -> Self {
        let Some(project) = state.projects.iter().find(|p| p.id == project_id) else {
            return Self::Here;
        };
        if project.server.is_none() {
            return Self::Here;
        }
        match state.server_of(project) {
            Some(server) if server.has(FEATURE_ATTACHMENTS) => Self::Server,
            // It said hello, without them: an older server.
            Some(server) if server.version.is_some() => Self::Refused(nodus_core::NO_ATTACHMENTS),
            _ => Self::Refused(nodus_core::OFFLINE),
        }
    }

    pub fn takes(self) -> bool {
        !matches!(self, Self::Refused(_))
    }
}

/// SRV-253: what a message carries, ready to write into it: for a session
/// on a server's board, uploaded there, with its paths there; otherwise as
/// it is. Fails in words for the composer's line (the bar's toast).
pub async fn ready_to_send(
    nodus: Nodus,
    project_id: String,
    items: Vec<CaptureAttachment>,
) -> Result<Vec<CaptureAttachment>, String> {
    if items.is_empty() {
        return Ok(items);
    }
    nodus
        .sessions()
        .upload_attachments(&project_id, items)
        .await
        .map_err(|err| format!("Couldn’t send the attachments: {}", err.message))
}

/// Whether the clipboard holds what ⌘V would attach (CHAT-065): files
/// copied in Finder, or a picture.
pub fn clipboard_attaches(cx: &App) -> bool {
    cx.read_from_clipboard().is_some_and(|item| {
        item.entries()
            .iter()
            .any(|entry| matches!(entry, ClipboardEntry::ExternalPaths(_) | ClipboardEntry::Image(_)))
    })
}

/// A field that takes attachments: where they're held, and where CHAT-066's
/// line about what was left out goes.
pub trait Attaches: Sized + 'static {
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
/// thread); the chips come then. For a server's session what can't be
/// uploaded is left out (SRV-253). False when none are paths.
pub fn attach_dropped<T: Attaches>(nodus: Nodus, paths: &[PathBuf], to: Destination, cx: &mut Context<'_, T>) -> bool {
    let paths: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|p| !p.is_empty())
        .collect();
    if paths.is_empty() {
        return false;
    }
    let to_server = to == Destination::Server;
    cx.spawn(async move |this, cx| {
        let came = nodus.capture().attach_dropped(paths, to_server).await;
        let _ = this.update(cx, |this, cx| admit(this, came, cx));
    })
    .detach();
    true
}

/// CHAT-065: ⌘V with files copied in Finder, or a picture, on the
/// clipboard attaches them; anything else pastes as text. True when it
/// attached.
pub fn attach_pasted<T: Attaches>(nodus: Nodus, to: Destination, cx: &mut Context<'_, T>) -> bool {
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
        return attach_dropped(nodus, &paths, to, cx);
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
pub fn chips(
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
pub fn picture_chip(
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
pub fn file_chip(id: impl Into<ElementId>, name: &str, path: &str, scale: f32, t: &Tokens) -> gpui::Stateful<Div> {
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
pub fn drop_wash(surface: Rgba, t: &Tokens) -> Rgba {
    crate::theme::ai::lerp(surface, t.accent, if t.dark { 0.16 } else { 0.08 })
}

/// CHAT-064: over a field while files are dragged over `group`, the word
/// that it takes them, on `wash`, its corners `radius`.
pub fn drop_hint(group: SharedString, radius: f32, wash: Rgba, scale: f32, t: &Tokens) -> AnyElement {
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

/// A thumbnail's `data:image/png;base64,…`, ready to draw (BGRA).
pub fn decode_thumb(url: &str) -> Option<Arc<RenderImage>> {
    let data = url.split_once("base64,")?.1;
    let bytes = base64_decode(data)?;
    let mut image = image::load_from_memory(&bytes).ok()?.to_rgba8();
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}

/// Standard base64, padding optional.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use nodus_domain::{FileAttachment, ImageAttachment};

    use super::*;

    #[test]
    fn decodes_base64_as_data_urls_hold_it() {
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("aGVsbG8").unwrap(), b"hello");
        assert_eq!(base64_decode("").unwrap(), b"");
        assert_eq!(base64_decode("a$"), None);
    }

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
            ..Attaching::default()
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
            too_big: vec!["huge.png".into()],
            ..Attaching::default()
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

    /// 18 SRV-253: for a server's session, folders and files over 50 MB
    /// are left out, and the notice names them.
    #[test]
    fn srv_253_what_cant_go_to_a_server_is_named() {
        let left = Attaching {
            attachments: vec![file("/notes.md")],
            folders: vec!["src".into()],
            too_big_to_send: vec!["dump.sql".into()],
            ..Attaching::default()
        };
        let mut attached = Attached::default();
        assert_eq!(
            attached.admit(left).as_deref(),
            Some(
                "Folders can’t go to a server, so src was left out. dump.sql is over 50 MB, too big to send to a server."
            )
        );
        assert_eq!(attached.items(), [file("/notes.md")]);
        assert_eq!(
            server_notice(&["a".into(), "b".into()], &["c".into(), "d".into()]).as_deref(),
            Some(
                "Folders can’t go to a server, so 2 were left out. 2 files are over 50 MB, too big to send to a server."
            )
        );
    }
}
