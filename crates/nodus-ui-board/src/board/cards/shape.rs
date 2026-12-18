//! Shapes on the board (spec 14, SHAPE-001, SHAPE-012…SHAPE-016): a
//! rectangle, ellipse, diamond, database, input/output or hexagon filled
//! with its colour's tint and edged in its tone, words centred in it; words
//! on their own; a picture. Selected, a shape shows an accent ring and
//! resizes from its edges; a double-click writes in it. A shape grows with
//! its words (SHAPE-050).

use std::cell::Cell;
use std::rc::Rc;

use gpui::component::Sizable as _;
use gpui::component::input::{InputEvent, Position, Textarea, TextareaState};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, CursorStyle, Entity, FontWeight, InteractiveElement, IntoElement,
    KeyBinding, KeyDownEvent, MouseButton, ObjectFit, ParentElement, PathBuilder, PathStyle, Pixels, Rgba,
    SharedString, StatefulInteractiveElement, Styled, StyledImage as _, Subscription, TextRun, Window, actions, canvas,
    div, img, point, px,
};
use lyon::tessellation::{LineCap, LineJoin, StrokeOptions};
use nodus_board::geometry::Point;
use nodus_board::routes::Side;
use nodus_board::shapes::{fitted_height, outline, words_box};
use nodus_domain::{BoardShape, Rect, ShapeEdge, ShapeFill, ShapeKind, TextSize};

use super::note::WithCaret;
use super::resize::{Handles, resize_zones};
use super::{BoardEnv, Resized, anim};
use crate::board::nodes::ShapeNode;
use crate::board::overlays::ink::shape_tone;
use crate::board::shapes;
use crate::theme::{self, fonts, motion};

/// The smallest a shape resizes to, in board units.
pub const SHAPE_MIN: f32 = 16.0;

/// Going on to a new shape on a side (SHAPE-064).
type NextShape = Rc<dyn Fn(Side, &mut Window, &mut App)>;

actions!(shape_text, [NextLeft, NextRight, NextUp, NextDown]);

/// A shape's field's key context: ⌥ and the arrows go on to a new shape
/// there, over the field's own moves by word (SHAPE-064).
const KEY_CONTEXT: &str = "ShapeText";

pub fn bind_keys(cx: &mut App) {
    let field = Some("ShapeText > Input");
    cx.bind_keys([
        KeyBinding::new("alt-left", NextLeft, field),
        KeyBinding::new("alt-right", NextRight, field),
        KeyBinding::new("alt-up", NextUp, field),
        KeyBinding::new("alt-down", NextDown, field),
    ]);
}

/// A shape's words: their size and line, by its text size; words on their
/// own are bigger (SHAPE-012, SHAPE-051).
pub fn words_size(shape: &BoardShape) -> (f32, f32) {
    let text = shape.kind == ShapeKind::Text;
    match (shape.style.text_size(), text) {
        (TextSize::Small, false) => (13.0, 18.0),
        (TextSize::Medium, false) => (15.0, 21.0),
        (TextSize::Large, false) => (20.0, 27.0),
        (TextSize::Small, true) => (14.0, 19.0),
        (TextSize::Medium, true) => (18.0, 24.0),
        (TextSize::Large, true) => (24.0, 31.0),
    }
}

/// A shape's words' weight: semibold unless it's set plain.
pub fn words_weight(shape: &BoardShape) -> FontWeight {
    if shape.style.bold() {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::NORMAL
    }
}

/// How tall words are when wrapped `w` wide, in board units.
fn words_height(text: &str, (size, line): (f32, f32), weight: FontWeight, w: f32, window: &Window) -> f32 {
    let text = if text.is_empty() { " " } else { text };
    let run = TextRun {
        len: text.len(),
        font: gpui::Font {
            weight,
            ..gpui::font(fonts::UI)
        },
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let rows = window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            px(size),
            &[run],
            Some(px(w.max(1.0))),
            None,
        )
        .map_or(1, |lines| {
            lines.iter().map(|l| l.wrap_boundaries().len() + 1).sum::<usize>()
        });
    rows.max(1) as f32 * line
}

/// SHAPE-050: a shape is as tall as its words need, never less than it was
/// made; the board grows it about its middle.
fn fit(env: &Rc<BoardEnv>, node: &ShapeNode<'_>, text: &str, window: &Window, cx: &mut App) {
    let shape = node.shape;
    if shape.kind == ShapeKind::Image {
        return;
    }
    let (w, h) = (node.node.size.width, node.node.size.height);
    let room = words_box(
        shape.kind,
        Rect {
            x: 0.0,
            y: 0.0,
            w: f64::from(w),
            h: f64::from(h),
        },
    );
    let words = words_height(text, words_size(shape), words_weight(shape), room.w as f32, window);
    let need = fitted_height(shape.kind, shape.h, f64::from(words));
    if (need - f64::from(h)).abs() > 0.5 {
        env.actions.fit_shape(&shape.id, need, cx);
    }
}

/// Strokes or fills a closed outline, in a canvas's bounds.
fn outline_path(line: &[Point], at: &dyn Fn(Point) -> gpui::Point<Pixels>, mut path: PathBuilder) -> PathBuilder {
    let mut pts = line.iter();
    if let Some(&first) = pts.next() {
        path.move_to(at(first));
        for &q in pts {
            path.line_to(at(q));
        }
    }
    path
}

/// A shape node.
pub fn render(env: &Rc<BoardEnv>, node: &ShapeNode<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
    let z = env.z();
    let t = theme::tokens(cx);
    let shape = node.shape;
    let (w, h) = (node.node.size.width, node.node.size.height);
    let (tint, edge, word_color) = shape_tone(&t, shape.color);
    let editing = env.renaming.as_deref() == Some(shape.id.as_str()) && shape.kind.has_text();
    let selected = node.node.selected;

    // MOTION-021: Claude drawing it: the outline traced, then the fill and
    // the words; words on their own typed; a picture coming into focus.
    let drawing = node.drawing.filter(|_| !editing);
    let body: AnyElement = match shape.kind {
        ShapeKind::Rect
        | ShapeKind::Ellipse
        | ShapeKind::Diamond
        | ShapeKind::Cylinder
        | ShapeKind::Parallelogram
        | ShapeKind::Hexagon => {
            let kind = shape.kind;
            let share = drawing.map(shapes::drawn_share);
            let mut fill = tint;
            if shape.style.fill() == ShapeFill::None {
                fill.a = 0.0;
            }
            if let Some((_, f, _)) = share {
                fill.a *= f;
            }
            let stroke = z.f(2.0);
            let line_style = shape.style.edge();
            let frame = canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let o = bounds.origin;
                    let bw = f64::from(f32::from(bounds.size.width));
                    let bh = f64::from(f32::from(bounds.size.height));
                    let at = |p: Point| point(o.x + px(p.x as f32), o.y + px(p.y as f32));
                    if fill.a > 0.0 {
                        let (body, _) = outline(
                            kind,
                            Rect {
                                x: 0.0,
                                y: 0.0,
                                w: bw,
                                h: bh,
                            },
                        );
                        if let Ok(body) = outline_path(&body, &at, PathBuilder::fill()).build() {
                            window.paint_path(body, fill);
                        }
                    }
                    if line_style == ShapeEdge::None {
                        return;
                    }
                    // The outline inside the box, so its edge is the box's.
                    let half = f64::from(stroke) / 2.0;
                    let inner = Rect {
                        x: half,
                        y: half,
                        w: (bw - 2.0 * half).max(0.0),
                        h: (bh - 2.0 * half).max(0.0),
                    };
                    let (line, lid) = outline(kind, inner);
                    let options = StrokeOptions::default()
                        .with_line_width(stroke)
                        .with_line_join(LineJoin::Round)
                        .with_line_cap(LineCap::Round);
                    let builder = || {
                        let b = PathBuilder::stroke(px(stroke)).with_style(PathStyle::Stroke(options));
                        if line_style == ShapeEdge::Dashed {
                            b.dash_array(&[px(stroke * 3.0), px(stroke * 2.5)])
                        } else {
                            b
                        }
                    };
                    match share {
                        Some((traced, _, _)) => {
                            let (part, _) = shapes::line_part(&line, f64::from(traced));
                            if let Ok(path) = outline_path(&part, &at, builder()).build() {
                                window.paint_path(path, edge);
                            }
                        }
                        None => {
                            for part in std::iter::once(&line).chain(lid.as_ref()) {
                                if let Ok(path) = outline_path(part, &at, builder()).build() {
                                    window.paint_path(path, edge);
                                }
                            }
                        }
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full();
            let room = words_box(
                kind,
                Rect {
                    x: 0.0,
                    y: 0.0,
                    w: f64::from(w),
                    h: f64::from(h),
                },
            );
            let words = words(
                env,
                node,
                words_size(shape),
                words_weight(shape),
                t.text_primary,
                (room.w as f32, room.h as f32),
                editing,
                share.map(|(_, _, w)| w),
                window,
                cx,
            );
            div()
                .relative()
                .size_full()
                .child(frame)
                .child(
                    div()
                        .absolute()
                        .left(z.px(room.x as f32))
                        .top(z.px(room.y as f32))
                        .w(z.px(room.w as f32))
                        .h(z.px(room.h as f32))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(words),
                )
                .into_any_element()
        }
        ShapeKind::Text => {
            let words = words(
                env,
                node,
                words_size(shape),
                words_weight(shape),
                word_color,
                (w, h),
                editing,
                drawing,
                window,
                cx,
            );
            div().size_full().flex().items_center().child(words).into_any_element()
        }
        ShapeKind::Image => {
            let radius = z.px(8.0);
            match &node.image {
                Some(path) => {
                    let picture = div()
                        .size_full()
                        .rounded(radius)
                        .overflow_hidden()
                        .shadow(t.sm())
                        .child(
                            img(path.clone())
                                .size_full()
                                .rounded(radius)
                                .object_fit(ObjectFit::Contain),
                        );
                    match drawing {
                        // Coming into focus as it fades in.
                        Some(p) => {
                            let e = motion::ease_out(p);
                            let blur = 10.0 * z.0 * (1.0 - e);
                            let picture = picture.scale(0.96 + 0.04 * e).group_opacity(e);
                            if blur > 0.05 {
                                picture.blur(px(blur)).into_any_element()
                            } else {
                                picture.into_any_element()
                            }
                        }
                        None => picture.into_any_element(),
                    }
                }
                None => div()
                    .size_full()
                    .rounded(radius)
                    .bg(t.bg_elevated)
                    .border(z.px(1.0))
                    .border_color(t.border)
                    .into_any_element(),
            }
        }
    };

    // SHAPE-013: selected, an accent ring just outside it, its corners
    // round with a rectangle's.
    let ring = (selected || editing).then(|| {
        let gap = z.f(3.0);
        let round = match shape.kind {
            ShapeKind::Rect => nodus_board::shapes::SHAPE_CORNER as f32 + 3.0,
            _ => 6.0,
        };
        div()
            .absolute()
            .left(px(-gap))
            .top(px(-gap))
            .w(z.px(w) + px(2.0 * gap))
            .h(z.px(h) + px(2.0 * gap))
            .rounded(z.px(round))
            .border(px(1.5))
            .border_color(t.accent)
    });
    let mut root = div()
        .relative()
        .w(z.px(w))
        .h(z.px(h))
        .when(shape.kind == ShapeKind::Text && !selected && !editing, |d| {
            d.cursor(CursorStyle::Arrow)
        })
        .child(body)
        .children(ring);
    if selected && !editing {
        // SHAPE-011: from its edges and corners, as notes resize.
        root = root.children(resize_zones(
            env,
            &shape.id,
            Resized::Shape(shape.id.clone()),
            (shape.x as f32, shape.y as f32, w, h),
            (SHAPE_MIN, SHAPE_MIN),
            12.0,
            Some(Handles {
                size: 9.0,
                border: 1.5,
                border_color: t.accent,
                fill: t.bg_elevated,
                radius: 2.0,
            }),
            window,
            cx,
        ));
    }
    root.into_any_element()
}

/// A shape's words, centred, or the field they're written in.
#[allow(clippy::too_many_arguments)]
fn words(
    env: &Rc<BoardEnv>,
    node: &ShapeNode<'_>,
    (size, line): (f32, f32),
    weight: FontWeight,
    color: Rgba,
    (w, h): (f32, f32),
    editing: bool,
    typed: Option<f32>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let z = env.z();
    let shape = node.shape;
    let text_only = shape.kind == ShapeKind::Text;
    if editing {
        return editor(env, node, (size, line), weight, color, (w, h), window, cx);
    }
    if typed.is_none() {
        fit(env, node, &shape.text, window, cx);
    }
    // MOTION-021: Claude typing them.
    let text: SharedString = match typed {
        Some(share) => {
            let n = (shape.text.chars().count() as f32 * share).ceil() as usize;
            shape.text.chars().take(n).collect::<String>().into()
        }
        None => shape.text.clone().into(),
    };
    div()
        .w(z.px(w))
        .max_h(z.px(h))
        .overflow_hidden()
        .font_family(fonts::UI)
        .font_weight(weight)
        .text_size(z.px(size))
        .line_height(z.px(line))
        .text_color(color)
        .when(!text_only, Styled::text_center)
        .child(text)
        .into_any_element()
}

/// Writing in a shape (SHAPE-012): Esc, ⌘Return or leaving the field puts
/// the words in.
struct ShapeEditor {
    field: Entity<TextareaState>,
    done: Rc<Cell<bool>>,
    _subscriptions: Vec<Subscription>,
}

#[allow(clippy::too_many_arguments)]
fn editor(
    env: &Rc<BoardEnv>,
    node: &ShapeNode<'_>,
    (size, line): (f32, f32),
    weight: FontWeight,
    color: Rgba,
    (w, h): (f32, f32),
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let z = env.z();
    let id = node.shape.id.clone();
    let editor = window.use_keyed_state(anim::key(&id, "shape-editor"), cx, {
        let env = env.clone();
        let id = id.clone();
        let text = node.shape.text.clone();
        move |window, cx: &mut Context<'_, ShapeEditor>| {
            let field = cx.new(|cx| {
                let mut state = TextareaState::new(window, cx).placeholder("Type…").context_menu(false);
                state.set_value(text.clone(), window, cx);
                let lines: Vec<&str> = text.split('\n').collect();
                let last = lines.last().map_or(0, |l| l.encode_utf16().count());
                state.set_cursor_position(
                    Position {
                        line: lines.len().saturating_sub(1) as u32,
                        character: last as u32,
                    },
                    window,
                    cx,
                );
                state
            });
            let done = Rc::new(Cell::new(false));
            let finishing = done.clone();
            let sub = cx.subscribe_in(&field, window, move |_, field, e: &InputEvent, _, cx| {
                if matches!(e, InputEvent::Blur) && !finishing.replace(true) {
                    let text = field.read(cx).value().to_string();
                    env.actions.edit_shape(&id, &text, cx);
                    env.actions.set_renaming(None, cx);
                }
            });
            let focus = field.clone();
            window.defer(cx, move |window, cx| focus.update(cx, |f, cx| f.focus(window, cx)));
            ShapeEditor {
                field,
                done,
                _subscriptions: vec![sub],
            }
        }
    });
    let (field, done) = {
        let e = editor.read(cx);
        (e.field.clone(), e.done.clone())
    };
    // SHAPE-050: it grows as the words are written.
    let text = field.read(cx).value().to_string();
    fit(env, node, &text, window, cx);
    let finish_field = field.clone();
    let env2 = env.clone();
    let platform = env.platform;
    let finish_id = id.clone();
    let next: NextShape = {
        let (field, env, done, id) = (field.clone(), env.clone(), done.clone(), id.clone());
        Rc::new(move |side, window, cx| {
            if !done.replace(true) {
                let text = field.read(cx).value().to_string();
                env.actions.edit_shape(&id, &text, cx);
                env.actions.set_renaming(None, cx);
            }
            env.actions.focus_board(window, cx);
            env.actions.edge_add(&id, side, cx);
        })
    };
    div()
        .id(anim::key(&id, "shape-field"))
        .relative()
        .w(z.px(w))
        .h(z.px(h))
        .font_family(fonts::UI)
        .font_weight(weight)
        .text_size(z.px(size))
        .line_height(z.px(line))
        .text_color(color)
        .cursor(CursorStyle::IBeam)
        .capture_key_down(move |e: &KeyDownEvent, window, cx| {
            let k = &e.keystroke;
            if k.key == "escape" || (k.key == "enter" && platform.mod_key(&k.modifiers)) {
                cx.stop_propagation();
                if !done.replace(true) {
                    let text = finish_field.read(cx).value().to_string();
                    env2.actions.edit_shape(&finish_id, &text, cx);
                    env2.actions.set_renaming(None, cx);
                }
                // The board's keys work again at once (A for an arrow…).
                env2.actions.focus_board(window, cx);
            }
        })
        // SHAPE-064: ⌥ and an arrow key put the words in and go on to a new
        // shape on that side (bound over the field's word moves).
        .key_context(KEY_CONTEXT)
        .on_action({
            let next = next.clone();
            move |_: &NextLeft, window, cx| next(Side::Left, window, cx)
        })
        .on_action({
            let next = next.clone();
            move |_: &NextRight, window, cx| next(Side::Right, window, cx)
        })
        .on_action({
            let next = next.clone();
            move |_: &NextUp, window, cx| next(Side::Top, window, cx)
        })
        .on_action(move |_: &NextDown, window, cx| next(Side::Bottom, window, cx))
        // Keys, presses and the wheel stay in the field (NOTEUI-016's way).
        .on_key_down(|_, window, _| window.prevent_default())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(-4.))
                .right(px(-14.))
                .child(WithCaret {
                    color: color.into(),
                    child: Textarea::new(&field)
                        .appearance(false)
                        .bordered(false)
                        .xsmall()
                        .h(gpui::relative(1.))
                        .text_size(z.px(size))
                        .line_height(z.px(line))
                        .fractional_line_height()
                        .font_family(fonts::UI)
                        .text_color(color)
                        .into_any_element(),
                }),
        )
        .into_any_element()
}
