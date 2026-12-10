//! A chart's data as a chart library draws it (27 MOB-141): grouped,
//! aggregated, ordered and stacked as [`Chart::layout`] has it, with the
//! axes, ticks, legend and look left to the library. The phone draws it
//! with Swift Charts; the Mac lays it out itself.

use crate::layout::{Dots, Slices, dot_data, plot_height, prepare, slices};
use crate::spec::{Chart, Domain, FieldDef, FieldType, MarkKind};

/// A chart, ready for a chart library.
#[derive(Debug, Clone, PartialEq)]
pub struct Plot {
    pub kind: MarkKind,
    /// Bars that run across: y is the categories and x the measure.
    pub horizontal: bool,
    /// The plot's own height, without its axes and legend.
    pub height: f32,
    /// Dots on a line's points.
    pub point: bool,
    /// A donut's hole, in points.
    pub inner_radius: Option<f32>,
    /// The axes as drawn, across and down; a pie has none.
    pub x: Option<PlotAxis>,
    pub y: Option<PlotAxis>,
    /// What the colours stand for, in the palette's order: the series, the
    /// groups of grouped bars with no series, or a pie's slices.
    pub keys: Vec<String>,
    /// Whether the keys show as a legend.
    pub legend: bool,
    /// Grouped bars' groups (`xOffset`), side by side in each category.
    pub groups: Vec<String>,
    pub marks: Vec<PlotMark>,
}

/// One of a chart's axes.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotAxis {
    pub scale: PlotScale,
    pub title: Option<String>,
    pub shown: bool,
}

/// What an axis maps.
#[derive(Debug, Clone, PartialEq)]
pub enum PlotScale {
    /// Categories, in this order.
    Band(Vec<String>),
    /// Numbers: from and to, when the spec or a share fixes them, else the
    /// library's span, with zero in it when `zero`. A share's ticks read as
    /// percentages.
    Linear {
        range: Option<(f64, f64)>,
        zero: bool,
        percent: bool,
    },
    /// Times, in ms since the epoch.
    Time { range: Option<(f64, f64)> },
}

/// Where a mark sits along an axis.
#[derive(Debug, Clone, PartialEq)]
pub enum PlotPos {
    Category(String),
    /// A number, or a time in ms since the epoch.
    Value(f64),
}

/// One bar, segment, point of a line or area, dot or slice.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotMark {
    /// Along the category or time axis (x, or y for horizontal bars); a
    /// dot's x. A slice's name.
    pub at: PlotPos,
    /// A dot's y.
    pub y: Option<PlotPos>,
    /// Where a bar or an area runs along the measure axis: from zero, or the
    /// stack under it, to its top. A line's point is at `hi`.
    pub lo: f64,
    pub hi: f64,
    /// Its own value, aggregated: a slice's size.
    pub value: f64,
    /// Its colour: its place in the keys.
    pub key: usize,
    /// Its place in the groups of grouped bars.
    pub group: Option<usize>,
}

impl Chart {
    /// The chart's data as a chart library draws it.
    pub fn plot(&self) -> Plot {
        match self.mark.kind {
            MarkKind::Arc => self.pie(),
            k if k.is_dot() => self.dots(),
            _ => self.series(),
        }
    }

    fn base(&self) -> Plot {
        Plot {
            kind: self.mark.kind,
            horizontal: self.horizontal(),
            height: self.height.unwrap_or(crate::spec::DEFAULT_HEIGHT),
            point: self.mark.point,
            inner_radius: self.mark.inner_radius,
            x: None,
            y: None,
            keys: Vec::new(),
            legend: false,
            groups: Vec::new(),
            marks: Vec::new(),
        }
    }

    /// Bars, lines and areas, as `layout`'s `series` has them.
    fn series(&self) -> Plot {
        let p = prepare(self);
        let horizontal = self.horizontal();
        // Grouped bars with no series take their colours from the groups.
        let by_group = p.series.is_empty() && !p.subs.is_empty();
        let legend = if by_group {
            p.subs.len() >= 2
        } else {
            self.series_channel().is_some_and(|c| c.legend) && p.series.len() >= 2
        };
        let measure = PlotAxis {
            scale: PlotScale::Linear {
                range: match p.meas.domain {
                    Some(Domain::Range(a, b)) => Some((a, b)),
                    _ if p.normalize => Some((0.0, 1.0)),
                    _ => None,
                },
                zero: p.meas.zero.unwrap_or(true),
                percent: p.normalize,
            },
            title: p.meas.axis_title(),
            shown: p.meas.shows_axis(),
        };
        let domain = PlotAxis {
            scale: if p.discrete {
                PlotScale::Band(p.cats.clone())
            } else {
                continuous(p.dom)
            },
            title: p.dom.axis_title(),
            shown: p.dom.shows_axis(),
        };
        let bands = if p.discrete { p.cats.len() } else { p.values.len() };
        let marks = p
            .marks
            .iter()
            .map(|m| PlotMark {
                at: if p.discrete {
                    PlotPos::Category(p.cats.get(m.d as usize).cloned().unwrap_or_default())
                } else {
                    PlotPos::Value(m.d)
                },
                y: None,
                lo: m.lo,
                hi: m.hi,
                value: m.value,
                key: if by_group { m.g } else { m.s },
                group: (!p.subs.is_empty()).then_some(m.g),
            })
            .collect();
        let (x, y) = if horizontal {
            (measure, domain)
        } else {
            (domain, measure)
        };
        Plot {
            height: plot_height(self, bands, horizontal),
            x: Some(x),
            y: Some(y),
            keys: if by_group { p.subs.clone() } else { p.series.clone() },
            legend,
            groups: p.subs.clone(),
            marks,
            ..self.base()
        }
    }

    /// Points, circles and squares, as `layout`'s `dots` has them.
    fn dots(&self) -> Plot {
        let e = &self.encoding;
        let (
            Some(xd),
            Some(yd),
            Some(Dots {
                dots,
                series,
                xcats,
                ycats,
            }),
        ) = (&e.x, &e.y, dot_data(self))
        else {
            return self.base();
        };
        let axis = |ch: &FieldDef, cats: &[String], zero: bool| PlotAxis {
            scale: if ch.kind.is_discrete() {
                PlotScale::Band(cats.to_vec())
            } else if ch.kind == FieldType::Temporal {
                continuous(ch)
            } else {
                PlotScale::Linear {
                    range: match ch.domain {
                        Some(Domain::Range(a, b)) => Some((a, b)),
                        _ => None,
                    },
                    zero: ch.zero.unwrap_or(zero),
                    percent: false,
                }
            },
            title: ch.axis_title(),
            shown: ch.shows_axis(),
        };
        let pos = |ch: &FieldDef, cats: &[String], v: f64| {
            if ch.kind.is_discrete() {
                PlotPos::Category(cats.get(v as usize).cloned().unwrap_or_default())
            } else {
                PlotPos::Value(v)
            }
        };
        let bands = if yd.kind.is_discrete() { ycats.len() } else { 0 };
        let marks = dots
            .iter()
            .map(|d| PlotMark {
                at: pos(xd, &xcats, d.x),
                y: Some(pos(yd, &ycats, d.y)),
                lo: 0.0,
                hi: d.y,
                value: d.y,
                key: d.s,
                group: None,
            })
            .collect();
        Plot {
            height: plot_height(self, bands, yd.kind.is_discrete()),
            x: Some(axis(xd, &xcats, false)),
            y: Some(axis(yd, &ycats, true)),
            legend: self.series_channel().is_some_and(|c| c.legend) && series.len() >= 2,
            keys: series,
            marks,
            ..self.base()
        }
    }

    /// Pies and donuts, as `layout`'s `arc` has them: the slices in the
    /// order they go round, each coloured by its place in the color
    /// channel's own order.
    fn pie(&self) -> Plot {
        let Some(Slices {
            names,
            values,
            color_order,
            ..
        }) = slices(self)
        else {
            return self.base();
        };
        let marks = names
            .iter()
            .zip(&values)
            .map(|(name, &value)| PlotMark {
                at: PlotPos::Category(name.clone()),
                y: None,
                lo: 0.0,
                hi: value,
                value,
                key: color_order.iter().position(|n| n == name).unwrap_or(0),
                group: None,
            })
            .collect();
        Plot {
            keys: color_order,
            legend: true,
            marks,
            ..self.base()
        }
    }
}

/// A continuous domain: numbers, or times.
fn continuous(ch: &FieldDef) -> PlotScale {
    let range = match ch.domain {
        Some(Domain::Range(a, b)) => Some((a, b)),
        _ => None,
    };
    if ch.kind == FieldType::Temporal {
        PlotScale::Time { range }
    } else {
        PlotScale::Linear {
            range,
            zero: ch.zero.unwrap_or(false),
            percent: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::spec::{PartKind, parse_visual};

    #[allow(clippy::needless_pass_by_value)] // Tests read clearer passing json! straight in.
    fn chart(spec: Value) -> Chart {
        let visual = parse_visual(&spec).expect("a chart");
        match visual.rows.into_iter().next().map(|p| p.kind) {
            Some(PartKind::Chart(chart)) => *chart,
            other => panic!("not a chart: {other:?}"),
        }
    }

    fn cat(name: &str) -> PlotPos {
        PlotPos::Category(name.into())
    }

    /// MOB-141: stacked bars come stacked, the series in order, as the
    /// Mac's chart draws them.
    #[test]
    fn mob_141_stacked_bars() {
        let plot = chart(json!({
            "mark": "bar",
            "data": {"values": [
                {"day": "Mon", "kind": "New", "n": 3},
                {"day": "Mon", "kind": "Back", "n": 2},
                {"day": "Tue", "kind": "New", "n": 4},
                {"day": "Tue", "kind": "New", "n": 1}
            ]},
            "encoding": {
                "x": {"field": "day", "type": "nominal"},
                "y": {"field": "n", "type": "quantitative", "title": "Visitors"},
                "color": {"field": "kind", "type": "nominal"}
            }
        }))
        .plot();
        assert_eq!(plot.kind, MarkKind::Bar);
        assert!(!plot.horizontal);
        assert_eq!(plot.keys, ["New", "Back"]);
        assert!(plot.legend);
        assert_eq!(
            plot.x.as_ref().unwrap().scale,
            PlotScale::Band(vec!["Mon".into(), "Tue".into()])
        );
        let y = plot.y.as_ref().unwrap();
        assert_eq!(y.title.as_deref(), Some("Visitors"));
        assert_eq!(
            y.scale,
            PlotScale::Linear {
                range: None,
                zero: true,
                percent: false
            }
        );
        let bars: Vec<(PlotPos, usize, f64, f64)> =
            plot.marks.iter().map(|m| (m.at.clone(), m.key, m.lo, m.hi)).collect();
        assert_eq!(
            bars,
            [
                (cat("Mon"), 0, 0.0, 3.0),
                (cat("Mon"), 1, 3.0, 5.0),
                // Tuesday's two rows of New sum.
                (cat("Tue"), 0, 0.0, 5.0),
            ]
        );
        assert_eq!(plot.height, crate::spec::DEFAULT_HEIGHT);
    }

    /// Horizontal bars: categories down y, the measure across x, sorted by
    /// it, and as tall as their bands need.
    #[test]
    fn horizontal_bars_sorted_by_their_measure() {
        let plot = chart(json!({
            "mark": "bar",
            "data": {"values": [{"page": "Home", "ms": 120}, {"page": "Cart", "ms": 340}, {"page": "Pay", "ms": 210}]},
            "encoding": {
                "y": {"field": "page", "type": "nominal", "sort": "-x"},
                "x": {"field": "ms", "type": "quantitative"}
            }
        }))
        .plot();
        assert!(plot.horizontal);
        assert_eq!(
            plot.y.unwrap().scale,
            PlotScale::Band(vec!["Cart".into(), "Pay".into(), "Home".into()])
        );
        assert_eq!(plot.x.unwrap().title.as_deref(), Some("ms"));
        assert!(plot.keys.is_empty());
        assert!(!plot.legend);
        // 3 bands of 26, at least 100.
        assert_eq!(plot.height, 100.0);
    }

    /// Grouped bars with no series take their colours from the groups.
    #[test]
    fn grouped_bars_colour_by_group() {
        let plot = chart(json!({
            "mark": "bar",
            "data": {"values": [
                {"q": "Q1", "year": "2025", "v": 1},
                {"q": "Q1", "year": "2026", "v": 2},
                {"q": "Q2", "year": "2025", "v": 3}
            ]},
            "encoding": {
                "x": {"field": "q", "type": "nominal"},
                "y": {"field": "v", "type": "quantitative"},
                "xOffset": {"field": "year", "type": "nominal"}
            }
        }))
        .plot();
        assert_eq!(plot.groups, ["2025", "2026"]);
        assert_eq!(plot.keys, ["2025", "2026"]);
        assert!(plot.legend);
        let groups: Vec<(Option<usize>, usize)> = plot.marks.iter().map(|m| (m.group, m.key)).collect();
        assert_eq!(groups, [(Some(0), 0), (Some(1), 1), (Some(0), 0)]);
    }

    /// A normalized stack runs 0 to 1, its ticks as percentages.
    #[test]
    fn normalized_bars_are_shares() {
        let plot = chart(json!({
            "mark": "bar",
            "data": {"values": [{"d": "a", "s": "x", "v": 1}, {"d": "a", "s": "y", "v": 3}]},
            "encoding": {
                "x": {"field": "d", "type": "nominal"},
                "y": {"field": "v", "type": "quantitative", "stack": "normalize"},
                "color": {"field": "s", "type": "nominal"}
            }
        }))
        .plot();
        assert_eq!(
            plot.y.unwrap().scale,
            PlotScale::Linear {
                range: Some((0.0, 1.0)),
                zero: true,
                percent: true
            }
        );
        let spans: Vec<(f64, f64)> = plot.marks.iter().map(|m| (m.lo, m.hi)).collect();
        assert_eq!(spans, [(0.0, 0.25), (0.25, 1.0)]);
    }

    /// A line over time: its points in time order, at their values, with the
    /// dots the spec asks for.
    #[test]
    fn a_line_over_time() {
        let plot = chart(json!({
            "mark": {"type": "line", "point": true},
            "data": {"values": [{"t": "2026-12-02", "v": 5}, {"t": "2026-12-01", "v": 3}]},
            "encoding": {
                "x": {"field": "t", "type": "temporal"},
                "y": {"field": "v", "type": "quantitative", "scale": {"zero": false}}
            }
        }))
        .plot();
        assert!(plot.point);
        assert_eq!(plot.x.unwrap().scale, PlotScale::Time { range: None });
        assert_eq!(
            plot.y.unwrap().scale,
            PlotScale::Linear {
                range: None,
                zero: false,
                percent: false
            }
        );
        let day = 86_400_000.0;
        let points: Vec<(PlotPos, f64)> = plot.marks.iter().map(|m| (m.at.clone(), m.hi)).collect();
        assert_eq!(
            points,
            [
                (PlotPos::Value(1_796_083_200_000.0), 3.0),
                (PlotPos::Value(1_796_083_200_000.0 + day), 5.0),
            ]
        );
    }

    /// Dots on two axes, each by its own type, coloured by series.
    #[test]
    fn dots_on_their_own_axes() {
        let plot = chart(json!({
            "mark": "circle",
            "data": {"values": [
                {"team": "Web", "ms": 120, "env": "prod"},
                {"team": "App", "ms": 90, "env": "dev"}
            ]},
            "encoding": {
                "x": {"field": "ms", "type": "quantitative"},
                "y": {"field": "team", "type": "nominal"},
                "color": {"field": "env", "type": "nominal"}
            }
        }))
        .plot();
        assert_eq!(plot.keys, ["prod", "dev"]);
        assert_eq!(plot.y.unwrap().scale, PlotScale::Band(vec!["Web".into(), "App".into()]));
        let dots: Vec<(PlotPos, Option<PlotPos>, usize)> =
            plot.marks.iter().map(|m| (m.at.clone(), m.y.clone(), m.key)).collect();
        assert_eq!(
            dots,
            [
                (PlotPos::Value(120.0), Some(cat("Web")), 0),
                (PlotPos::Value(90.0), Some(cat("App")), 1),
            ]
        );
    }

    /// A donut's slices go round biggest first when theta sorts, but keep
    /// their colours from the color channel's own order.
    #[test]
    fn slices_keep_their_colours_when_sorted() {
        let plot = chart(json!({
            "mark": {"type": "arc", "innerRadius": 40},
            "data": {"values": [{"k": "Card", "v": 2}, {"k": "Cash", "v": 5}, {"k": "Card", "v": 1}]},
            "encoding": {
                "theta": {"field": "v", "type": "quantitative", "sort": "descending"},
                "color": {"field": "k", "type": "nominal"}
            }
        }))
        .plot();
        assert_eq!(plot.inner_radius, Some(40.0));
        assert!(plot.x.is_none() && plot.y.is_none());
        assert_eq!(plot.keys, ["Card", "Cash"]);
        assert!(plot.legend);
        let slices: Vec<(PlotPos, f64, usize)> = plot.marks.iter().map(|m| (m.at.clone(), m.value, m.key)).collect();
        assert_eq!(slices, [(cat("Cash"), 5.0, 1), (cat("Card"), 3.0, 0)]);
    }
}
