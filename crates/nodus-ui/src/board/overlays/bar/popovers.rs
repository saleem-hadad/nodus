//! Above the pill: the slash menu (BAR-014, BAR-015), the `@` picker
//! (BAR-043) and the note's colour picker (BAR-022). They sit with their
//! left edge at the pill's (the `@` picker as wide as the pill) and their
//! bottom 8px above its top, rise in over 120ms, and sink away as they rose
//! once closed (MOTION-011).

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, CursorStyle, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use nodus_board::compose::Target;

use super::Popover;
use super::view::{note_gradient, view_hue};
use crate::board::canvas::BoardCanvas;
use crate::board::hud::rgba_mix;
use crate::components::color_swatches::color_swatches;
use crate::components::frosted::frosted;
use crate::components::icon::{Icon, icon};
use crate::components::mention::Mentions as _;
use crate::components::presence::inert;
use crate::components::tween::enter;
use crate::theme::tokens::{DUR_FAST, RADIUS_LG, TEXT_SM, Tokens, inset_shadow, rgba};
use crate::theme::{fonts, motion};

impl BoardCanvas {
    /// The `@` picker or the menu while it's open, else the colour picker
    /// or the model menu while it's up; else the last of them leaving.
    pub(crate) fn render_bar_popover(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let commands = self.bar_commands();
        let mentions = self.mention_items(window, cx);
        let open = if !mentions.is_empty() {
            Some(Popover::Mention(mentions))
        } else if !commands.is_empty() {
            let active = self.overlays.bar.active.min(commands.len() - 1);
            Some(Popover::Menu(commands, active))
        } else if self.overlays.bar.picking && self.overlays.bar.target == Some(Target::Note) {
            Some(Popover::Picker)
        } else if self.overlays.bar.model_open && self.overlays.bar.target.is_none() {
            Some(Popover::Model)
        } else {
            None
        };
        let (popover, leaving) = self.overlays.bar.popover.frame("bar-popover-drawn", open, window, cx)?;
        let rise = match (leaving, &popover) {
            (Some(shown), _) => shown,
            (None, Popover::Menu(..)) => enter(window, cx, "bar-menu", DUR_FAST, motion::ease_out),
            (None, Popover::Mention(..)) => enter(window, cx, "bar-mention", DUR_FAST, motion::ease_out),
            (None, Popover::Picker) => enter(window, cx, "bar-picker", DUR_FAST, motion::ease_out),
            (None, Popover::Model) => enter(window, cx, "bar-model", DUR_FAST, motion::ease_out),
        };
        Some(self.render_popover(t, &popover, rise, leaving.is_none(), window, cx))
    }

    /// A popover `rise` of the way in; inert unless `live`.
    fn render_popover(
        &mut self,
        t: &Tokens,
        popover: &Popover,
        rise: f32,
        live: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let (key, body) = match popover {
            Popover::Menu(commands, active) => ("bar-menu", self.render_slash_menu(t, commands, *active, cx)),
            Popover::Mention(items) => ("bar-mention", self.mention_list(items, t, 1., cx)),
            Popover::Picker => ("bar-picker", self.render_picker(window, cx)),
            Popover::Model => ("bar-model", self.render_model_menu(t, cx)),
        };
        let card = div()
            .id(if live { key } else { "bar-popover-leaving" })
            .occlude()
            .rounded(RADIUS_LG)
            .map(|d| frosted(d, rgba_mix(t.bg_elevated, 0.96), 24., 1.8))
            .shadow(t.lg())
            .cursor(CursorStyle::Arrow)
            .group_opacity(rise)
            .translate(px(0.), px(6. * (1. - rise)))
            // Keeps the keyboard in the field.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(body)
            .when(live && key == "bar-picker", |d| {
                d.child(crate::board::overlays::bounds_probe(cx.entity().downgrade(), |c, b| {
                    c.overlays.bar.picker_area[0] = Some(b);
                }))
            })
            .when(live && key == "bar-model", |d| {
                d.child(crate::board::overlays::bounds_probe(cx.entity().downgrade(), |c, b| {
                    c.overlays.bar.model_area[0] = Some(b);
                }))
            });
        // MODEL-020: the model menu stands over its chip, at the pill's right;
        // BAR-043: the `@` picker spans the pill.
        let popover = div()
            .absolute()
            .map(|d| match key {
                "bar-model" => d.right_0(),
                "bar-mention" => d.left_0().right_0(),
                _ => d.left_0(),
            })
            .bottom_full()
            .pb(px(8.))
            .child(card);
        if live {
            popover.into_any_element()
        } else {
            inert(popover).into_any_element()
        }
    }

    fn render_slash_menu(
        &mut self,
        t: &Tokens,
        commands: &[nodus_board::compose::SlashCommand],
        highlighted: usize,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let color = self.overlays.bar.color;
        let (_, ink) = view_hue(t);
        let options = commands.iter().enumerate().map(|(i, c)| {
            let target = c.target;
            let (hover, pick) = (cx.entity().downgrade(), cx.entity().downgrade());
            let glyph = match target {
                Target::View => icon(Icon::LayoutDashboard, 15., 2., ink).into_any_element(),
                Target::Note => div()
                    .size(px(14.))
                    .rounded(px(3.))
                    .bg(note_gradient(color))
                    .shadow(vec![inset_shadow(0., 0., 0., 0.5, rgba(0, 0, 0, 0.2))])
                    .into_any_element(),
            };
            div()
                .id(("bar-option", i))
                .flex()
                .items_center()
                .gap(px(8.))
                .py(px(6.))
                .px(px(8.))
                .rounded(px(8.))
                .text_color(t.text_primary)
                .when(i == highlighted, |d| d.bg(t.bg_selected))
                .on_hover(move |h, _, cx| {
                    if *h && let Some(c) = hover.upgrade() {
                        c.update(cx, |c, cx| {
                            c.overlays.bar.active = i;
                            cx.notify();
                        });
                    }
                })
                .on_click(move |_, window, cx| {
                    if let Some(c) = pick.upgrade() {
                        c.update(cx, |c, cx| c.bar_pick(target, window, cx));
                    }
                })
                .child(
                    div()
                        .flex_none()
                        .size(px(28.))
                        .rounded(px(7.))
                        .bg(t.bg_hover)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(glyph),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(52.))
                        .font_family(fonts::mono())
                        .text_size(TEXT_SM)
                        .line_height(px(16.8))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(c.command),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(TEXT_SM)
                        .line_height(px(16.8))
                        .text_color(t.text_secondary)
                        .child(c.description),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .w(px(340.))
            .p(px(5.))
            .children(options)
            .into_any_element()
    }

    /// MODEL-020: the model menu, for the session the bar sends into or
    /// the ones it starts.
    fn render_model_menu(&mut self, t: &Tokens, cx: &mut Context<'_, Self>) -> AnyElement {
        let choice = self.bar_model_choice(cx);
        let (model_me, effort_me) = (cx.entity().downgrade(), cx.entity().downgrade());
        let on_model: crate::model_menu::OnModel = Rc::new(move |model, window, cx| {
            if let Some(c) = model_me.upgrade() {
                c.update(cx, |c, cx| {
                    c.bar_pick_model(nodus_domain::ModelSwitch::Model(model), window, cx);
                });
            }
        });
        let on_effort: crate::model_menu::OnEffort = Rc::new(move |effort, window, cx| {
            if let Some(c) = effort_me.upgrade() {
                c.update(cx, |c, cx| {
                    c.bar_pick_model(nodus_domain::ModelSwitch::Effort(effort), window, cx);
                });
            }
        });
        crate::model_menu::menu(t, "bar-model-row", &choice, 1., &on_model, &on_effort)
    }

    /// The eight swatches; a pick sets the colour, closes, refocuses the field.
    fn render_picker(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let on_pick: crate::components::ColorHandler = Rc::new(move |color, window, cx| {
            if let Some(c) = me.upgrade() {
                c.update(cx, |c, cx| {
                    c.overlays.bar.color = color;
                    c.overlays.bar.picking = false;
                    c.bar_focus_field(window, cx);
                    cx.notify();
                });
            }
        });
        div()
            .py(px(8.))
            .px(px(10.))
            .child(color_swatches(self.overlays.bar.color, &on_pick, window, cx))
            .into_any_element()
    }
}
