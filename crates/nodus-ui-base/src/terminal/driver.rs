//! The test driver's stand-in expanded cards (decision D11): the
//! `terminal` command's `card` action, in `nodus-ui`'s `terminal_driver`,
//! puts them here, and the terminal layers draw them.

/// A stand-in expanded card (the `card` action).
#[derive(Debug, Clone)]
pub struct TestCard {
    pub session_id: String,
    pub shell: bool,
    pub project_id: String,
    /// The card's flow rect.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// The board's viewport: flow (0, 0) lands at (vx, 52 + vy).
    pub vx: f32,
    pub vy: f32,
    pub zoom: f32,
}

#[derive(Default)]
pub struct TestCards(pub Vec<TestCard>);

impl gpui::Global for TestCards {}

/// The stand-in cards' bodies, as `.card-term` lays them out: below the 40 px
/// title bar, padding 8 4 8 12, the terminal background, all at the zoom.
pub fn test_cards(window: &mut gpui::Window, cx: &mut gpui::App) -> Vec<gpui::AnyElement> {
    use gpui::{IntoElement, ParentElement, Styled, div, px};
    let Some(cards) = cx.try_global::<TestCards>().map(|c| c.0.clone()) else {
        return Vec::new();
    };
    cards
        .into_iter()
        .map(|c| {
            let z = c.zoom;
            let terminals = super::card::CardTerminals::new(c.project_id.clone(), z, cx);
            terminals.set_enabled(&c.session_id, c.shell, true, cx);
            let el = terminals.element(&c.session_id, window, cx);
            let body = div()
                .w(px(c.w * z))
                .h(px((c.h - 40.0) * z))
                .pt(px(8.0 * z))
                .pr(px(4.0 * z))
                .pb(px(8.0 * z))
                .pl(px(12.0 * z))
                .bg(super::element::rgb(super::element::TERM_BG))
                .children(el.map(|el| div().relative().size_full().child(el)));
            // Placed in the window, under the windows over the board.
            gpui::deferred(
                gpui::anchored()
                    .position(gpui::point(px(c.vx + c.x * z), px(52.0 + c.vy + (c.y + 40.0) * z)))
                    .child(body),
            )
            .with_priority(1)
            .into_any_element()
        })
        .collect()
}
