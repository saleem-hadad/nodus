//! A doc's editor (spec 24, DOC-040…DOC-056): the file's markdown drawn
//! formatted as you type, the marks showing only on the caret's lines, in
//! a column at most 640 wide; or as raw markdown (`M↓`, DOC-047). It saves
//! itself into the file and follows the file as it changes on disk. One
//! editor per doc while the app runs ([`editor`]): the open doc on the
//! board and its pane in the session window both draw it.

pub mod asks;
pub mod chrome;
pub mod comments;
pub mod editor;
pub mod history;
pub mod keys;
pub mod lines;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ElementId, Entity, FontWeight, Global, InteractiveElement, IntoElement,
    MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div,
};
use nodus_domain::{DocFile, SessionStatus};

use self::editor::DocEditor;
use crate::state::AppState;
use crate::theme::tokens::Tokens;
use crate::units::fu;

pub use self::keys::bind_keys;

/// DOC-040: the text's column: at most this wide, centred.
pub const COLUMN: f32 = 640.0;
/// DOC-040: space above the text, at its sides and below it.
const ABOVE: f32 = 26.0;
const SIDES: f32 = 30.0;
const BELOW: f32 = 60.0;

/// What a doc's message line says (DOC-033).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    /// Its Claude's, after the sparkle (DOC-101, DOC-102).
    pub claude: bool,
    /// With `Its Claude` as a link that shows it (DOC-102).
    pub its_claude: bool,
}

impl Message {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            claude: false,
            its_claude: false,
        }
    }
}

/// DOC-047: the docs showing their raw markdown, while the app runs.
#[derive(Default)]
pub struct DocModes {
    raw: HashSet<String>,
}

impl Global for DocModes {}

/// DOC-047: whether a doc shows its raw markdown.
pub fn shows_raw(doc_id: &str, cx: &App) -> bool {
    cx.try_global::<DocModes>().is_some_and(|m| m.raw.contains(doc_id))
}

/// DOC-047: `M↓` pressed: the raw markdown, or the doc as it reads.
pub fn toggle_raw(doc_id: &str, cx: &mut App) {
    let modes = cx.default_global::<DocModes>();
    if !modes.raw.remove(doc_id) {
        modes.raw.insert(doc_id.to_owned());
    }
    cx.refresh_windows();
}

/// DOC-064: the line each doc's caret is to start on (from 0) when the
/// editor next takes the keyboard, instead of the end of its text
/// (DOC-030): a new doc's third.
#[derive(Default)]
pub struct DocCarets {
    lines: HashMap<String, usize>,
}

impl Global for DocCarets {}

/// DOC-064: `doc_id`'s caret starts at the start of `line` when its editor
/// next takes the keyboard.
pub fn start_caret_on(doc_id: &str, line: usize, cx: &mut App) {
    cx.default_global::<DocCarets>().lines.insert(doc_id.to_owned(), line);
}

/// The line `doc_id`'s caret was asked to start on, if it was; asking once.
pub fn take_caret_line(doc_id: &str, cx: &mut App) -> Option<usize> {
    cx.try_global::<DocCarets>()?;
    cx.default_global::<DocCarets>().lines.remove(doc_id)
}

/// The byte offset where `line` (from 0) starts in `text`; its end when it
/// has fewer lines.
pub fn line_start(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    text.match_indices('\n')
        .nth(line - 1)
        .map_or(text.len(), |(at, _)| at + 1)
}

/// Each doc's editor, by doc id, while the app runs (DOC-046: its history
/// survives collapsing and reopening).
#[derive(Default)]
struct DocEditors(HashMap<String, Entity<DocEditor>>);

impl Global for DocEditors {}

/// The doc's editor, made the first time it's drawn.
pub fn editor(doc_id: &str, project_id: &str, path: &str, state: &Entity<AppState>, cx: &mut App) -> Entity<DocEditor> {
    if let Some(editor) = find(doc_id, cx) {
        return editor;
    }
    let (id, project, path, state) = (doc_id.to_owned(), project_id.to_owned(), path.to_owned(), state.clone());
    let editor = cx.new(|cx| DocEditor::new(id, project, path, state, cx));
    cx.default_global::<DocEditors>()
        .0
        .insert(doc_id.to_owned(), editor.clone());
    editor
}

/// The doc's editor, if it has been drawn.
pub fn find(doc_id: &str, cx: &App) -> Option<Entity<DocEditor>> {
    cx.try_global::<DocEditors>()?.0.get(doc_id).cloned()
}

fn all(cx: &App) -> Vec<Entity<DocEditor>> {
    cx.try_global::<DocEditors>()
        .map(|e| e.0.values().cloned().collect())
        .unwrap_or_default()
}

/// DOC-053: the doc's file changed on disk (or Nodus saved it): its editor
/// follows.
pub fn file_changed(doc_id: &str, file: &DocFile, by: &str, cx: &mut App) {
    if let Some(editor) = find(doc_id, cx) {
        editor.update(cx, |e, cx| e.file_changed(file, by, cx));
    }
}

/// A session's status changed: the doc whose Claude it is follows its
/// turn (DOC-094, DOC-101, DOC-102).
pub fn claude_status(session_id: &str, status: SessionStatus, cx: &mut App) {
    for editor in all(cx) {
        if editor.read(cx).claude_id(cx).as_deref() == Some(session_id) {
            editor.update(cx, |e, cx| e.claude_status(status, cx));
        }
    }
}

/// DOC-051: a doc's pending save written now: it collapsed, or its pane
/// closed.
pub fn flush(doc_id: &str, cx: &mut App) {
    if let Some(editor) = find(doc_id, cx) {
        editor.update(cx, DocEditor::flush);
    }
}

/// DOC-051: every pending save written now: the board is closing.
pub fn flush_all(cx: &mut App) {
    for editor in all(cx) {
        editor.update(cx, DocEditor::flush);
    }
}

/// DOC-051: the app is quitting: every pending save written before it goes.
pub fn save_before_quit(cx: &mut App) {
    for editor in all(cx) {
        editor.update(cx, |e, _| e.save_before_quit());
    }
}

/// DOC-052: the window gained focus: whether each file is committed, again.
pub fn check_git(cx: &mut App) {
    for editor in all(cx) {
        editor.update(cx, DocEditor::check_git);
    }
}

/// DOC-027: the doc left the board: its pending save written, and its
/// editor let go.
pub fn forget(doc_id: &str, cx: &mut App) {
    flush(doc_id, cx);
    if let Some(editors) = cx.try_global::<DocEditors>()
        && editors.0.contains_key(doc_id)
    {
        cx.default_global::<DocEditors>().0.remove(doc_id);
    }
}

/// DOC-030: the doc just opened: its editor takes the keyboard, with the
/// caret at the end of the text (`at_end`), or where it was.
pub fn focus(doc_id: &str, at_end: bool, window: &mut Window, cx: &mut App) {
    if let Some(editor) = find(doc_id, cx) {
        let handle = editor.read(cx).focus.clone();
        window.focus(&handle, cx);
        if at_end {
            editor.update(cx, DocEditor::opened);
        }
    }
}

/// DOC-052: the save state, 11.5 in `text_tertiary`, or `status_waiting`
/// when a save failed. Nothing until the file has been read.
pub fn save_state(editor: Option<&Entity<DocEditor>>, t: &Tokens, cx: &App) -> Option<AnyElement> {
    let state = editor?.read(cx).save_state()?;
    let failed = matches!(state, editor::SaveState::Failed(_));
    Some(
        div()
            .flex_none()
            .min_w_0()
            .text_size(fu(11.5))
            .line_height(fu(15.))
            .text_color(if failed { t.status_waiting } else { t.text_tertiary })
            .truncate()
            .child(SharedString::from(state.label()))
            .into_any_element(),
    )
}

/// DOC-049: why a file that's there can't be edited here, if it can't.
pub fn unreadable(file: &DocFile) -> Option<&'static str> {
    if file.too_large {
        Some("This file is too large to edit here (over 2 MB).")
    } else if file.not_text {
        Some("This file isn’t UTF-8 text, so it can’t be edited here.")
    } else {
        None
    }
}

/// DOC-056: what an open doc says when its file isn't there.
pub fn gone_text(path: &str) -> String {
    format!("{path} isn’t there any more. It may have been moved or deleted, or be on another branch.")
}

/// What to do from the doc's text: take its card off the board (DOC-056).
pub type OnRemove = Rc<dyn Fn(&mut Window, &mut App)>;

/// A doc whose file can't be edited, drawn read-only: gone (DOC-056), or
/// too large or not text (DOC-049), whose text wasn't read, with the line
/// saying why above where it would be. `on_remove` is the `Remove from
/// board` a doc whose file is gone shows.
pub fn page(
    id: impl Into<ElementId>,
    path: &str,
    file: &DocFile,
    on_remove: Option<OnRemove>,
    t: &Tokens,
) -> AnyElement {
    let id = id.into();
    if !file.exists {
        return gone(id, path, on_remove, t);
    }
    let note = unreadable(file).map(|why| {
        div()
            .w_full()
            .mb(fu(10.))
            .text_size(fu(12.5))
            .line_height(fu(18.))
            .text_color(t.text_tertiary)
            .child(why)
    });
    let body = file.text.strip_suffix('\n').unwrap_or(&file.text);
    let mut at = 0;
    let rows: Vec<AnyElement> = body
        .split('\n')
        .map(|l| {
            let row = lines::raw_line(l.strip_suffix('\r').unwrap_or(l), at, t).0;
            at += l.len() + 1;
            row
        })
        .collect();
    div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .child(
            div().w_full().pt(fu(ABOVE)).px(fu(SIDES)).pb(fu(BELOW)).child(
                div()
                    .w_full()
                    .max_w(fu(COLUMN))
                    .mx_auto()
                    .flex()
                    .flex_col()
                    .text_color(t.text_primary)
                    .children(note)
                    .children(rows),
            ),
        )
        .into_any_element()
}

/// DOC-056: the file isn't there: says so, with `Remove from board`.
fn gone(id: ElementId, path: &str, on_remove: Option<OnRemove>, t: &Tokens) -> AnyElement {
    let button = on_remove.map(|remove| {
        div()
            .id("doc-gone-remove")
            .px(fu(12.))
            .h(fu(28.))
            .flex()
            .items_center()
            .rounded(fu(6.))
            .border(fu(1.))
            .border_color(t.border_strong)
            .bg(t.bg_elevated)
            .text_size(fu(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.text_primary)
            .hover(|d| d.bg(t.bg_hover))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                remove(window, cx);
            })
            .child("Remove from board")
    });
    div()
        .id(id)
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(fu(14.))
        .px(fu(40.))
        .child(
            div()
                .max_w(fu(420.))
                .text_center()
                .text_size(fu(13.))
                .line_height(fu(19.))
                .text_color(t.text_secondary)
                .child(SharedString::from(gone_text(path))),
        )
        .children(button)
        .into_any_element()
}

/// What `Its Claude` on the message line does: shows its Claude (DOC-102).
pub type OnItsClaude = Rc<dyn Fn(&mut Window, &mut App)>;

/// DOC-033: the doc's message line: 30 tall with a hairline above it,
/// empty until something is said; its Claude's news after the sparkle
/// (DOC-101), and `Its Claude` as a link where it says so (DOC-102).
pub fn message_line(message: Option<&Message>, its_claude: Option<OnItsClaude>, scale: f32, t: &Tokens) -> AnyElement {
    let link = message.filter(|m| m.its_claude).and(its_claude).map(|show| {
        div()
            .id("doc-message-its-claude")
            .flex_none()
            .text_color(t.accent)
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .hover(Styled::underline)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                show(window, cx);
            })
            .child("Its Claude")
    });
    div()
        .flex_none()
        .w_full()
        .h(fu(30.))
        .px(fu(14.))
        .flex()
        .items_center()
        .gap(fu(6.))
        .border_t(fu(1.))
        .border_color(t.separator)
        .text_size(fu(12.))
        .text_color(t.text_secondary)
        .when_some(message, |d, m| {
            d.when(m.claude, |d| {
                d.child(crate::theme::ai::sparkle(
                    12.0 * scale,
                    2.0,
                    crate::theme::ai::SPARKLE,
                    0.0,
                ))
            })
            .child(div().min_w_0().truncate().child(SharedString::from(m.text.clone())))
        })
        .children(link)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_049_says_why_a_file_cant_be_edited() {
        let big = DocFile {
            exists: true,
            too_large: true,
            ..DocFile::default()
        };
        assert_eq!(
            unreadable(&big),
            Some("This file is too large to edit here (over 2 MB).")
        );
        let binary = DocFile {
            exists: true,
            not_text: true,
            ..DocFile::default()
        };
        assert_eq!(
            unreadable(&binary),
            Some("This file isn’t UTF-8 text, so it can’t be edited here.")
        );
        assert_eq!(unreadable(&DocFile::default()), None);
    }

    #[test]
    fn doc_064_finds_where_a_new_docs_caret_starts() {
        let intent = nodus_board::docs::new_doc_text(nodus_board::docs::NewDocKind::Intent, "Saved searches");
        let at = line_start(&intent, nodus_board::docs::NEW_DOC_CARET_LINE);
        assert_eq!(&intent[..at], "# Saved searches\n\n");
        assert_eq!(&intent[at..at + 2], "\n\n", "on the blank line above the first section");
        let blank = "# Saved searches\n\n";
        assert_eq!(line_start(blank, 2), blank.len());
        assert_eq!(line_start(blank, 0), 0);
        assert_eq!(line_start("one line", 5), 8);
    }

    #[test]
    fn doc_056_says_the_file_is_gone() {
        assert_eq!(
            gone_text("docs/plan.md"),
            "docs/plan.md isn’t there any more. It may have been moved or deleted, or be on another branch."
        );
    }
}
