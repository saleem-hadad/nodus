//! What Claude shows in a chat besides words (27 MOB-140, MOB-141): its
//! visuals and forms, read by `nodus-visual` as the Mac's chat reads them,
//! for Swift to draw natively. A chart comes as its data, grouped, ordered
//! and stacked ([`nodus_visual::Plot`]), for Swift Charts; a form as its
//! questions and choices, with what was sent once it's answered. A form's
//! answers go back to Claude as the envelope the Mac sends (CHAT-027), made
//! here by [`form_message`].
//!
//! [`crate::ChatReader::newest`] reads each visual and form among the
//! entries it gives, so a spec never crosses to Swift and back, where a
//! table built from rows would lose its columns' order.

use nodus_domain::{Answers, ChatEntry};
use nodus_visual::questions::{self, Form, FormState, letter};
use nodus_visual::spec::{Part, PartKind, Stat, Table, Tone, Visual};
use nodus_visual::{Plot, PlotAxis, PlotMark, PlotPos, PlotScale, parse_form, parse_visual};
use serde_json::{Map, Value, json};

/// What a visual or a form can't be shown with: the spec isn't one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum ShowError {
    #[error("{message}")]
    Invalid { message: String },
}

/// What one chat entry shows, read: `{"visual": …}`, `{"form": …}`, or
/// `{"cant": {"what", "why"}}` when its spec can't be read, in the Mac's
/// words (`This chart can’t be shown`). Other entries show nothing here.
pub(crate) fn show(entry: &ChatEntry) -> Option<Value> {
    Some(match entry {
        ChatEntry::Visual { spec, .. } => match parse_visual(spec) {
            Ok(visual) => json!({ "visual": visual_json(&visual) }),
            Err(why) => cant("This chart can’t be shown", &why),
        },
        ChatEntry::Questions { spec, answered, .. } => match parse_form(spec) {
            Ok(form) => {
                let mut read = form_json(&form);
                if let Some(answers) = answered {
                    read["answered"] = state_json(&FormState::from_answers(&form, answers));
                }
                json!({ "form": read })
            }
            Err(why) => cant("These questions can’t be shown", &why),
        },
        _ => return None,
    })
}

fn cant(what: &str, why: &str) -> Value {
    json!({ "cant": { "what": what, "why": why } })
}

/// The message that answers the form `spec` (a `questions` entry's, as JSON)
/// with what was picked and written, `state`:
/// `{"picks": [[choice, …], …], "texts": […], "notes": […], "extra": "…"}`,
/// each by question, a choice by its place among the question's choices
/// (its own, then `Other / none of these`). It's the `<nodus-answers>`
/// envelope `to` the form's entry `to`, titled as the form is (CHAT-027),
/// with the answers as `nodus_visual::answers_json` makes them.
#[uniffi::export]
pub fn form_message(to: &str, spec: &str, state: &str) -> Result<String, ShowError> {
    let invalid = |message: String| ShowError::Invalid { message };
    let spec: Value = serde_json::from_str(spec).map_err(|err| invalid(format!("The form isn't JSON: {err}")))?;
    let form = parse_form(&spec).map_err(invalid)?;
    let state: Value = serde_json::from_str(state).map_err(|err| invalid(format!("The answers aren't JSON: {err}")))?;
    let state = state_of(&form, &state);
    Ok(Answers {
        to: to.to_owned(),
        title: form.title.clone(),
        answers: questions::answers_json(&form, &state),
    }
    .to_message())
}

/// A form's state from Swift's JSON: anything missing is blank.
fn state_of(form: &Form, state: &Value) -> FormState {
    let mut out = FormState::new(form);
    let list = |key: &str| state.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    for (i, picks) in list("picks").iter().enumerate().take(form.questions.len()) {
        let choices = form.questions[i].shown_choices().len();
        for pick in picks.as_array().into_iter().flatten().filter_map(Value::as_u64) {
            let pick = usize::try_from(pick).unwrap_or(usize::MAX);
            if pick < choices && !out.picked(i, pick) {
                out.toggle(form, i, pick);
            }
        }
    }
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    for (i, t) in list("texts").iter().enumerate().take(form.questions.len()) {
        out.texts[i] = text(t);
    }
    for (i, n) in list("notes").iter().enumerate().take(form.questions.len()) {
        out.notes[i] = text(n);
    }
    out.extra = state.get("extra").map(text).unwrap_or_default();
    out
}

fn state_json(state: &FormState) -> Value {
    json!({
        "picks": state.picks,
        "texts": state.texts,
        "notes": state.notes,
        "extra": state.extra,
    })
}

/// A form as the Mac's asks it (FORM-002…FORM-011): its questions, each
/// with its choices lettered a, b, c… and `Other / none of these` last, the
/// Send button's words, and whether it has the form's own notes.
fn form_json(form: &Form) -> Value {
    let questions: Vec<Value> = form
        .questions
        .iter()
        .map(|q| {
            let choices: Vec<Value> = q
                .shown_choices()
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    with(
                        json!({ "letter": letter(i).to_string(), "label": c.label, "recommended": c.recommended }),
                        "detail",
                        c.detail.as_deref(),
                    )
                })
                .collect();
            let question = json!({
                "title": q.title,
                "multiple": q.multiple,
                "text": q.text,
                "placeholder": q.placeholder.clone().unwrap_or_else(|| "Write your answer".into()),
                "choices": choices,
            });
            let question = with(question, "tag", q.tag.as_deref().filter(|t| !t.is_empty()));
            with(question, "detail", q.detail.as_deref().filter(|d| !d.trim().is_empty()))
        })
        .collect();
    json!({
        "title": form.title,
        "submit": form.submit_label(),
        "notes": form.has_notes(),
        "questions": questions,
    })
}

/// `value` with `key` set, when there's something to set it to.
fn with(mut value: Value, key: &str, set: Option<&str>) -> Value {
    if let Some(set) = set {
        value[key] = json!(set);
    }
    value
}

/// A visual: its title, then its parts top to bottom.
fn visual_json(visual: &Visual) -> Value {
    let rows: Vec<Value> = visual.rows.iter().map(part_json).collect();
    with(
        json!({ "rows": rows }),
        "title",
        visual.title.as_deref().filter(|t| !t.trim().is_empty()),
    )
}

/// A part: `{"kind", "title"?, …}`, with a `chart`, `stats`, `table`,
/// `text` (Markdown) or `columns` (parts side by side).
fn part_json(part: &Part) -> Value {
    let mut out = match &part.kind {
        PartKind::Chart(chart) => json!({ "kind": "chart", "chart": plot_json(&chart.plot(), chart.title.as_deref()) }),
        PartKind::Stats(stats) => json!({ "kind": "stats", "stats": stats.iter().map(stat_json).collect::<Vec<_>>() }),
        PartKind::Table(table) => json!({ "kind": "table", "table": table_json(table) }),
        PartKind::Text(markdown) => json!({ "kind": "text", "text": markdown }),
        PartKind::Columns(parts) => {
            json!({ "kind": "columns", "columns": parts.iter().map(part_json).collect::<Vec<_>>() })
        }
    };
    if let Some(title) = part.title.as_deref().filter(|t| !t.trim().is_empty()) {
        out["title"] = json!(title);
    }
    out
}

fn stat_json(stat: &Stat) -> Value {
    let tone = match stat.tone {
        Tone::Neutral => "neutral",
        Tone::Good => "good",
        Tone::Bad => "bad",
    };
    with(
        json!({ "label": stat.label, "value": stat.value, "tone": tone }),
        "note",
        stat.note.as_deref(),
    )
}

/// A table with every row as wide as the widest, and which columns hold
/// numbers, to right-align them.
fn table_json(table: &Table) -> Value {
    let width = table.width();
    let rows: Vec<Vec<&str>> = table
        .rows
        .iter()
        .map(|row| (0..width).map(|i| row.get(i).map_or("", |c| c.text.as_str())).collect())
        .collect();
    let numeric: Vec<bool> = (0..width).map(|i| table.numeric(i)).collect();
    json!({ "columns": table.columns, "rows": rows, "numeric": numeric })
}

/// A chart's data, for Swift Charts.
fn plot_json(plot: &Plot, title: Option<&str>) -> Value {
    let mut out = Map::new();
    out.insert("mark".into(), json!(mark_name(plot.kind)));
    out.insert("horizontal".into(), json!(plot.horizontal));
    out.insert("height".into(), json!(plot.height));
    out.insert("point".into(), json!(plot.point));
    if let Some(r) = plot.inner_radius {
        out.insert("innerRadius".into(), json!(r));
    }
    if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
        out.insert("title".into(), json!(title));
    }
    for (key, axis) in [("x", &plot.x), ("y", &plot.y)] {
        if let Some(axis) = axis {
            out.insert(key.into(), axis_json(axis));
        }
    }
    out.insert("keys".into(), json!(plot.keys));
    out.insert("legend".into(), json!(plot.legend));
    out.insert("groups".into(), json!(plot.groups));
    out.insert("marks".into(), plot.marks.iter().map(mark_json).collect());
    Value::Object(out)
}

fn mark_name(kind: nodus_visual::spec::MarkKind) -> &'static str {
    use nodus_visual::spec::MarkKind;
    match kind {
        MarkKind::Bar => "bar",
        MarkKind::Line => "line",
        MarkKind::Area => "area",
        MarkKind::Point => "point",
        MarkKind::Circle => "circle",
        MarkKind::Square => "square",
        MarkKind::Arc => "arc",
    }
}

/// `{"scale": "band" | "linear" | "time", "categories"?, "from"?, "to"?,
/// "zero", "percent", "title"?, "shown"}`.
fn axis_json(axis: &PlotAxis) -> Value {
    let mut out = json!({ "shown": axis.shown, "zero": false, "percent": false });
    let range = |out: &mut Value, range: Option<(f64, f64)>| {
        if let Some((from, to)) = range {
            out["from"] = json!(from);
            out["to"] = json!(to);
        }
    };
    match &axis.scale {
        PlotScale::Band(categories) => {
            out["scale"] = json!("band");
            out["categories"] = json!(categories);
        }
        PlotScale::Linear {
            range: span,
            zero,
            percent,
        } => {
            out["scale"] = json!("linear");
            out["zero"] = json!(zero);
            out["percent"] = json!(percent);
            range(&mut out, *span);
        }
        PlotScale::Time { range: span } => {
            out["scale"] = json!("time");
            range(&mut out, *span);
        }
    }
    with(out, "title", axis.title.as_deref())
}

/// A mark's place along an axis is a string for a category, or a number
/// (a time in ms since the epoch).
fn pos_json(pos: &PlotPos) -> Value {
    match pos {
        PlotPos::Category(name) => json!(name),
        PlotPos::Value(v) => json!(v),
    }
}

fn mark_json(mark: &PlotMark) -> Value {
    let mut out = json!({
        "at": pos_json(&mark.at),
        "lo": mark.lo,
        "hi": mark.hi,
        "value": mark.value,
        "key": mark.key,
    });
    if let Some(y) = &mark.y {
        out["y"] = pos_json(y);
    }
    if let Some(group) = mark.group {
        out["group"] = json!(group);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visual(spec: Value) -> Value {
        show(&ChatEntry::Visual {
            id: "toolu_1".into(),
            at: 0.0,
            spec,
        })
        .expect("a visual shows")
    }

    /// MOB-141: stats, a table and a chart, read for Swift: the table's
    /// columns in the order Claude wrote them, a chart's bars stacked.
    #[test]
    fn mob_141_a_visual_is_read_for_swift() {
        let shown = visual(json!({
            "title": "This week",
            "rows": [
                {"stats": [{"label": "Visitors", "value": 1200, "note": "+8%", "tone": "good"}]},
                {"title": "Pages", "table": {"rows": [{"page": "Home", "views": 900}, {"page": "Pricing", "views": 300}]}},
                {"chart": {
                    "title": "By day",
                    "mark": "bar",
                    "data": {"values": [{"day": "Mon", "n": 3}, {"day": "Tue", "n": 4}]},
                    "encoding": {"x": {"field": "day", "type": "nominal"}, "y": {"field": "n", "type": "quantitative"}}
                }}
            ]
        }));
        let visual = &shown["visual"];
        assert_eq!(visual["title"], "This week");
        let rows = visual["rows"].as_array().unwrap();
        assert_eq!(
            rows[0],
            json!({"kind": "stats", "stats": [{"label": "Visitors", "value": "1200", "tone": "good", "note": "+8%"}]})
        );
        assert_eq!(
            rows[1],
            json!({"kind": "table", "title": "Pages", "table": {
                "columns": ["page", "views"],
                "rows": [["Home", "900"], ["Pricing", "300"]],
                "numeric": [false, true]
            }})
        );
        let chart = &rows[2]["chart"];
        assert_eq!(chart["mark"], "bar");
        assert_eq!(chart["title"], "By day");
        assert_eq!(
            chart["x"],
            json!({"scale": "band", "categories": ["Mon", "Tue"], "shown": true, "zero": false, "percent": false, "title": "day"})
        );
        assert_eq!(
            chart["marks"][1],
            json!({"at": "Tue", "lo": 0.0, "hi": 4.0, "value": 4.0, "key": 0})
        );
    }

    /// A visual that isn't one says so, in the Mac's words.
    #[test]
    fn a_broken_visual_says_why() {
        let shown = visual(json!({"rows": [{"chart": {"mark": "bar"}}]}));
        assert_eq!(shown["cant"]["what"], "This chart can’t be shown");
        assert!(shown["cant"]["why"].as_str().unwrap().starts_with("rows[0].chart"));
    }

    fn form() -> Value {
        json!({
            "title": "Pick the hero image",
            "questions": [
                {"tag": "Q1", "title": "Which hero?", "name": "hero", "choices": [
                    {"label": "Dusk", "detail": "Warm, quiet", "recommended": true},
                    "Harbour"
                ]},
                {"title": "Which pages?", "multiple": true, "choices": ["Home", "Pricing"]},
                {"title": "Anything else?", "type": "text"}
            ]
        })
    }

    /// MOB-140: a form as the Mac asks it, and what was sent once it's
    /// answered.
    #[test]
    fn mob_140_a_form_is_read_for_swift() {
        let answered = json!({"hero": "Harbour", "Which pages?": ["Home"], "Anything else?": "skipped"});
        let shown = show(&ChatEntry::Questions {
            id: "toolu_2".into(),
            at: 0.0,
            spec: form(),
            answered: Some(answered),
        })
        .unwrap();
        let form = &shown["form"];
        assert_eq!(form["submit"], "Send answers");
        assert_eq!(form["notes"], true);
        let hero = &form["questions"][0];
        assert_eq!(hero["tag"], "Q1");
        assert_eq!(
            hero["choices"],
            json!([
                {"letter": "a", "label": "Dusk", "recommended": true, "detail": "Warm, quiet"},
                {"letter": "b", "label": "Harbour", "recommended": false},
                {"letter": "c", "label": "Other / none of these", "recommended": false}
            ])
        );
        assert_eq!(form["questions"][2]["placeholder"], "Write your answer");
        assert_eq!(
            form["answered"],
            json!({"picks": [[1], [0], []], "texts": ["", "", ""], "notes": ["", "", ""], "extra": ""})
        );
    }

    /// CHAT-027: the answers go as the envelope the Mac sends, keyed by
    /// question in the form's order, a pick by its value.
    #[test]
    fn chat_027_answers_go_as_the_envelope() {
        let state = json!({
            "picks": [[0], [1, 0]],
            "texts": ["", "", " Ship it "],
            "notes": [" on the home page ", ""],
            "extra": "Thanks"
        });
        let message = form_message("toolu_2", &form().to_string(), &state.to_string()).unwrap();
        assert_eq!(
            message,
            "<nodus-answers to=\"toolu_2\" title=\"Pick the hero image\">\n{\n  \"hero\": \"Dusk\",\n  \"hero (note)\": \"on the home page\",\n  \"Which pages?\": [\n    \"Home\",\n    \"Pricing\"\n  ],\n  \"Anything else?\": \"Ship it\",\n  \"Additional notes\": \"Thanks\"\n}\n</nodus-answers>"
        );
        let answers = Answers::from_message(&message).unwrap();
        assert_eq!(answers.to, "toolu_2");
        // Nothing picked or written: each question is skipped.
        let blank = form_message("toolu_2", &form().to_string(), "{}").unwrap();
        assert_eq!(
            Answers::from_message(&blank).unwrap().answers,
            json!({"hero": "skipped", "Which pages?": "skipped", "Anything else?": "skipped"})
        );
        assert!(matches!(
            form_message("toolu_2", "{}", "{}"),
            Err(ShowError::Invalid { .. })
        ));
    }
}
