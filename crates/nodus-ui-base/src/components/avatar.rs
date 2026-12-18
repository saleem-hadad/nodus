//! A member's avatar (SRV-045): on server boards' title bars, presence and
//! the session window's messages.

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{FontWeight, ObjectFit, ParentElement, Styled, StyledImage, div, img, px};

use crate::theme::tokens::Tokens;

/// A member's avatar, round: GitHub's picture once the core has fetched it
/// (SRV-045), their login's first letter until then.
pub fn avatar(login: &str, file: Option<PathBuf>, size: f32, t: Tokens) -> gpui::Div {
    let initial = login
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    div()
        .size(px(size))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(t.bg_selected)
        .text_size(px(size * 0.45))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text_secondary)
        .map(|d| match file {
            Some(file) => d.child(img(file).size(px(size)).rounded_full().object_fit(ObjectFit::Cover)),
            None => d.child(initial),
        })
}
