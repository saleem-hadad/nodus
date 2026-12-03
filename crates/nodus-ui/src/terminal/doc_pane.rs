//! A doc's pane in the session window (spec 24, DOC-035, DOC-036): the
//! window as MODAL describes it, with a doc's own header (its `FileText`,
//! title and path, the save state, `M↓`, then the pane's buttons), and the
//! doc's editor with its message line under it, the text's column centred.
//! Esc never closes the window (MODAL-003).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, SharedString, Styled, Subscription, Window, div, px, relative,
};

use super::panes::doc_pane;
use super::session_window::pane_buttons;
use crate::board::cards::doc::{ClaudeNow, ITS_CLAUDE, SHOW_MARKDOWN, bar_button, markdown_mark};
use crate::components::icon::{Icon, icon};
use crate::doc_editor;
use crate::doc_editor::editor::DocEditor;
use crate::platform::Platform;
use crate::state::AppState;
use crate::theme::tokens::*;
use crate::theme::{self, fonts};

/// SPLIT-008: how far a pane the keyboard isn't in fades toward its background.
const UNFOCUSED_VEIL: f32 = 0.3;

/// DOC-036: the window's close button's tooltip while it shows the doc alone.
pub fn close_tooltip(platform: Platform) -> String {
    let keys = if platform.is_mac() { "⌘W" } else { "Ctrl+Shift+W" };
    format!("Close ({keys}). The doc stays open on the board.")
}

/// The session window's pane for one doc.
pub struct DocPane {
    state: Entity<AppState>,
    pub doc_id: String,
    /// The pane's id among the window's (`doc:<id>`).
    pub pane_id: String,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl DocPane {
    pub fn new(
        state: Entity<AppState>,
        doc_id: String,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let handle = cx.focus_handle();
        // MODAL-007: the pane opened in front takes the keyboard, which its
        // editor takes from it once drawn.
        if focus {
            window.focus(&handle, cx);
        }
        let subscriptions = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            // DOC-051: its pane closing writes a pending save.
            cx.on_release(|pane, cx| doc_editor::flush(&pane.doc_id, cx)),
        ];
        Self {
            pane_id: doc_pane(&doc_id),
            doc_id,
            focus: handle,
            _subscriptions: subscriptions,
            state,
        }
    }

    /// SPLIT-008: another pane has the keyboard.
    fn unfocused(&self, cx: &App) -> bool {
        let panes = &self.state.read(cx).session_window;
        panes.len() > 1 && panes.focused() != Some(self.pane_id.as_str())
    }

    /// Which of the window's rounded corners this pane has.
    fn outer_corners(&self, cx: &App) -> [bool; 4] {
        let panes = &self.state.read(cx).session_window;
        let index = panes.ids().iter().position(|id| *id == self.pane_id).unwrap_or(0);
        super::panes::outer_corners(panes.len().max(1), index)
    }

    /// DOC-036: `FileText`, the title (MODAL-014's place and type) with the
    /// path under it, the save state, `M↓`, then the pane's buttons.
    fn header(
        &self,
        title: String,
        path: &str,
        editor: &Entity<DocEditor>,
        claude: Option<ClaudeNow>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let t = theme::tokens(cx);
        let focused = !self.unfocused(cx);
        let rounded = self.outer_corners(cx);
        let raw = doc_editor::shows_raw(&self.doc_id, cx);
        let md = self.doc_id.clone();
        // DOC-084: on while it shows, in a pane of its own or beside the text.
        let claude_on = {
            let s = self.state.read(cx);
            s.shows_doc_claude(&self.doc_id)
                || editor
                    .read(cx)
                    .claude_id(cx)
                    .is_some_and(|id| s.session_window.contains(&id))
        };
        let (state, doc) = (self.state.clone(), self.doc_id.clone());
        // DOC-036: while its Claude works or waits, DOC-022's first lines.
        let doing = match claude {
            Some(now) => Some(now.render(&self.doc_id, 11.5, 1.0, &t, window, cx)),
            None => doc_editor::save_state(Some(editor), &t, cx),
        };
        let heading = div()
            .flex()
            .flex_col()
            .justify_center()
            .min_w_0()
            .flex_1()
            .child(
                div()
                    .font_family(fonts::DISPLAY)
                    .text_size(TEXT_MD)
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(!focused, |d| d.text_color(t.text_secondary))
                    .truncate()
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .mt(px(1.))
                    .font_family(fonts::mono())
                    .text_size(TEXT_XS)
                    .line_height(relative(1.4))
                    .text_color(t.text_tertiary)
                    .truncate()
                    .child(SharedString::from(nodus_domain::shown_path(path))),
            );
        let actions = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .flex_none()
            .children(doing.map(|s| div().mr(px(4.)).child(s)))
            .child(bar_button(
                "doc-pane-md".into(),
                SHOW_MARKDOWN,
                raw,
                &t,
                markdown_mark,
                move |_, cx| doc_editor::toggle_raw(&md, cx),
            ))
            .child(bar_button(
                "doc-pane-claude".into(),
                ITS_CLAUDE,
                claude_on,
                &t,
                |c| icon(Icon::Sparkles, 14., 2., c).into_any_element(),
                move |_, cx| state.update(cx, |s, cx| s.toggle_doc_claude(&doc, cx)),
            ))
            .children(pane_buttons(
                &self.state,
                &self.pane_id,
                close_tooltip(Platform::CURRENT),
                window,
                cx,
            ));
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .flex_none()
            .h(px(48.))
            .pl(px(16.))
            .pr(px(10.))
            .bg(t.bg_elevated)
            // The panel clips square, so the window's corners are rounded here.
            .when(rounded[0], |d| d.rounded_tl(RADIUS_XL))
            .when(rounded[1], |d| d.rounded_tr(RADIUS_XL))
            .border_b(px(0.5))
            .border_color(t.separator)
            .child(icon(Icon::FileText, 14., 2., t.text_secondary))
            .child(heading)
            .child(actions)
            .into_any_element()
    }
}

impl DocPane {
    /// DOC-084: its Claude in the doc's pane, as on the board: a column 300
    /// wide, the sparkle and its name over its chat.
    fn claude_column(
        &self,
        path: &str,
        claude: Option<&str>,
        project_id: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let t = theme::tokens(cx);
        let chat = claude
            .and_then(|id| super::card::CardTerminals::new(project_id.to_owned(), 1.0, cx).element(id, window, cx));
        div()
            .id("doc-pane-claude-column")
            .flex_none()
            .w(px(nodus_domain::BoardDoc::CLAUDE_W as f32))
            .h_full()
            .flex()
            .flex_col()
            .bg(t.bg_sunken)
            .border_l(px(1.))
            .border_color(t.separator)
            .child(
                div()
                    .flex_none()
                    .h(px(38.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .border_b(px(1.))
                    .border_color(t.separator)
                    .child(theme::ai::sparkle(13.0, 2.0, theme::ai::SPARKLE, 0.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(nodus_domain::claude_title(path))),
                    ),
            )
            .child(div().flex_1().min_h_0().children(chat.or_else(|| {
                Some(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px(px(24.))
                        .text_center()
                        .text_size(px(11.5))
                        .text_color(t.text_tertiary)
                        .child(nodus_domain::CHAT_EMPTY)
                        .into_any_element(),
                )
            })))
            .into_any_element()
    }
}

impl Render for DocPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let t = theme::tokens(cx);
        let (doc, read, message) = {
            let s = self.state.read(cx);
            let board = s.board.as_ref();
            let doc = board.and_then(|b| b.docs.iter().find(|d| d.id == self.doc_id)).cloned();
            let read = s.docs.read.get(&self.doc_id).cloned();
            let message = doc.as_ref().and_then(|d| {
                let title = |id: &str| {
                    board?
                        .cards
                        .iter()
                        .find(|c| c.node.session_id == id)
                        .map(crate::board::layout::card_title)
                };
                crate::board::docs::doc_message(&s.docs, d, crate::parity::now_ms(cx), title)
            });
            (doc, read, message)
        };
        let Some(doc) = doc else {
            return div().id("doc-pane-gone").size_full().into_any_element();
        };
        let title = read
            .as_ref()
            .map_or_else(|| nodus_domain::file_stem(&doc.path), |r| r.face.title.clone());
        // DOC-036: the editor, the board's open doc's own.
        let Some(project_id) = self.state.read(cx).board.as_ref().map(|b| b.project.id.clone()) else {
            return div().id("doc-pane-gone").size_full().into_any_element();
        };
        let editor = doc_editor::editor(&self.doc_id, &project_id, &doc.path, &self.state, cx);
        let remove: doc_editor::OnRemove = {
            let (state, id) = (self.state.clone(), self.doc_id.clone());
            std::rc::Rc::new(move |_, cx| state.update(cx, |s, cx| s.remove_docs(vec![id.clone()], cx)))
        };
        editor.update(cx, |e, _| {
            e.on_remove = Some(remove);
            e.editable = true;
        });
        // The pane's keyboard is its editor's.
        if self.focus.is_focused(window) {
            let handle = editor.read(cx).focus.clone();
            window.focus(&handle, cx);
        }
        // DOC-022: its Claude, which the board keeps off its canvas.
        let claude = doc.session_id.as_ref().and_then(|id| {
            let s = self.state.read(cx);
            let card = s.board.as_ref()?.cards.iter().find(|c| &c.node.session_id == id)?;
            Some((id.clone(), card.status, card.live))
        });
        let now = claude
            .as_ref()
            .and_then(|(_, status, live)| ClaudeNow::of(*status, *live));
        let header = self.header(title, &doc.path, &editor, now, window, cx);
        let message = editor
            .read(cx)
            .message()
            .or_else(|| message.map(doc_editor::Message::plain));
        // DOC-102: `Its Claude` on the message line shows it.
        let show_claude: doc_editor::OnItsClaude = {
            let (state, doc_id) = (self.state.clone(), self.doc_id.clone());
            std::rc::Rc::new(move |_, cx| {
                state.update(cx, |s, cx| {
                    if !s.shows_doc_claude(&doc_id) {
                        s.show_doc_claude(&doc_id, cx);
                    }
                });
            })
        };
        // DOC-084: with the window full, its Claude shows in the doc's pane.
        let column = self.state.read(cx).shows_doc_claude(&self.doc_id).then(|| {
            self.claude_column(
                &doc.path,
                claude.as_ref().map(|c| c.0.as_str()),
                &project_id,
                window,
                cx,
            )
        });
        // DOC-036, DOC-111: the comment margin, as on the board.
        let margin = self
            .state
            .read(cx)
            .shows_doc_margin(&self.doc_id)
            .then(|| doc_editor::comments::margin(&self.doc_id, &project_id, &editor, &self.state, cx));
        let rounded = self.outer_corners(cx);
        let dim = self.unfocused(cx);
        let focus = self.focus.clone();
        let body = div()
            .id("doc-pane-body")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(t.bg_elevated)
            .when(rounded[3], |d| d.rounded_bl(RADIUS_XL))
            .when(rounded[2], |d| d.rounded_br(RADIUS_XL))
            // MODAL-008: a press in the body gives the pane the keyboard.
            .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&focus, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(div().flex_1().min_w_0().h_full().child(editor))
                    .children(margin)
                    .children(column),
            )
            .child(doc_editor::message_line(message.as_ref(), Some(show_claude), 1.0, &t))
            .when(dim, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(gpui::Rgba {
                            a: UNFOCUSED_VEIL,
                            ..t.bg_elevated
                        })
                        .when(rounded[3], |d| d.rounded_bl(RADIUS_XL))
                        .when(rounded[2], |d| d.rounded_br(RADIUS_XL)),
                )
            });
        div()
            .id(SharedString::from(format!("doc-pane-{}", self.doc_id)))
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .line_height(relative(1.4))
            .child(header)
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_036_the_window_on_a_doc_alone_says_what_closing_it_does() {
        assert_eq!(
            close_tooltip(Platform::Mac),
            "Close (⌘W). The doc stays open on the board."
        );
        assert_eq!(
            close_tooltip(Platform::Windows),
            "Close (Ctrl+Shift+W). The doc stays open on the board."
        );
    }
}
