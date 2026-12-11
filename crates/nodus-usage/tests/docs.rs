//! USAGE-212: `docs/usage.md`, the page every **What's counted** opens,
//! lists every value an event can hold. This fails when a feature, a via or
//! kind of one, or an `app_daily` range isn't on it, or when it lists one
//! the code doesn't have.

use std::collections::BTreeSet;

use nodus_usage::{Arch, Board, By, Cards, Feature, Few, HoursOpen, Os, Projects, Prompts, ServerProjects, Via};

const DOCS: &str = include_str!("../../../docs/usage.md");

/// The cells of the table row that starts with `` `name` ``, the first
/// being that name.
fn row(name: &str) -> Vec<&'static str> {
    let start = format!("| `{name}` |");
    let line = DOCS
        .lines()
        .find(|line| line.starts_with(&start))
        .unwrap_or_else(|| panic!("docs/usage.md has no row for `{name}`"));
    let cells: Vec<&str> = line.split('|').map(str::trim).collect();
    // The text before the first `|` and after the last.
    cells[1..cells.len() - 1].to_vec()
}

/// The values a cell holds: each in backticks.
fn ticked(cell: &str) -> BTreeSet<&str> {
    cell.split('`').skip(1).step_by(2).collect()
}

fn set<T: Copy>(all: &[T], as_str: fn(T) -> &'static str) -> BTreeSet<&'static str> {
    all.iter().map(|v| as_str(*v)).collect()
}

#[test]
fn usage_212_the_docs_list_each_feature_with_its_vias_and_kinds() {
    for &feature in Feature::ALL {
        let name = feature.as_str();
        // `feature`, What, `via`, and `kind` in the tables that have one.
        let cells = row(name);
        let vias = feature.vias().iter().map(|v| v.as_str()).collect();
        assert_eq!(ticked(cells[2]), vias, "docs/usage.md: {name}'s vias");
        let kinds = feature.kinds().iter().map(|k| k.as_str()).collect();
        let listed = cells.get(3).map(|cell| ticked(cell)).unwrap_or_default();
        assert_eq!(listed, kinds, "docs/usage.md: {name}'s kinds");
    }
}

#[test]
fn usage_212_the_docs_say_what_each_via_means() {
    let section = DOCS
        .split_once("### Where from")
        .expect("docs/usage.md has no Where from")
        .1;
    let listed: BTreeSet<&str> = section
        .lines()
        .filter_map(|line| line.strip_prefix("- `")?.split_once("`:"))
        .map(|(via, _)| via)
        .collect();
    assert_eq!(listed, set(Via::ALL, Via::as_str), "docs/usage.md: the vias");
}

#[test]
fn usage_212_the_docs_list_every_property_and_its_values() {
    let properties: [(&str, BTreeSet<&str>); 11] = [
        ("hours_open", set(HoursOpen::ALL, HoursOpen::as_str)),
        ("prompts", set(Prompts::ALL, Prompts::as_str)),
        ("cards", set(Cards::ALL, Cards::as_str)),
        ("projects", set(Projects::ALL, Projects::as_str)),
        ("server_projects", set(ServerProjects::ALL, ServerProjects::as_str)),
        ("rails", set(Few::ALL, Few::as_str)),
        ("views", set(Few::ALL, Few::as_str)),
        ("by", set(By::ALL, By::as_str)),
        ("board", set(Board::ALL, Board::as_str)),
        ("os", set(Os::ALL, Os::as_str)),
        ("arch", set(Arch::ALL, Arch::as_str)),
    ];
    for (name, values) in properties {
        let cells = row(name);
        let listed = ticked(cells.last().unwrap());
        assert_eq!(listed, values, "docs/usage.md: {name}'s values");
    }
    for name in ["app_version", "os_version", "$geoip_disable", "feature", "via", "kind"] {
        row(name);
    }
}
