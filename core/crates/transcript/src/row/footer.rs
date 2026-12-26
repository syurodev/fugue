//! The quiet footer of a completed assistant turn: `model · 12s · 1.2k tokens`. Only the last
//! assistant message of a turn carries it, and only once the turn is over. A missing field is left
//! out rather than guessed.

use std::collections::{HashMap, HashSet};

use super::group::worked_millis;
use super::item::{first, format_duration, join_non_empty, trim_tenth, RowItem};
use crate::item::Kind;

/// The footers by item id. `skip` holds the turns a window cut at either end.
pub(crate) fn turn_footers(items: &[RowItem], running: bool, skip: &HashSet<&str>) -> HashMap<String, String> {
    let mut order: Vec<&str> = Vec::new();
    let mut by_turn: HashMap<&str, Vec<&RowItem>> = HashMap::new();
    for item in items {
        let turn = item.turn_id.as_str();
        by_turn.entry(turn).or_insert_with(|| {
            order.push(turn);
            Vec::new()
        });
        if let Some(members) = by_turn.get_mut(turn) {
            members.push(item);
        }
    }
    let newest = items.last().map(|item| item.turn_id.as_str());
    order
        .into_iter()
        .filter(|turn| !(running && Some(*turn) == newest || skip.contains(turn)))
        .filter_map(|turn| footer_of(by_turn.get(turn)?))
        .collect()
}

/// The turn origin the host records for a turn the vendor opened.
const VENDOR_ORIGIN: &str = "vendor";

fn footer_of(turn: &[&RowItem]) -> Option<(String, String)> {
    if turn.iter().any(|item| item.streaming) {
        return None;
    }
    let last = turn.iter().rev().find(|item| item.kind == Kind::AssistantMessage)?;
    let tokens = turn
        .iter()
        .filter(|item| item.kind == Kind::Usage)
        .fold(0i64, |sum, item| sum.saturating_add(item.meta.input_tokens.saturating_add(item.meta.output_tokens)));
    // A name in angle brackets is no model: the CLI puts `<synthetic>` on an answer of its own,
    // that of `/context` for one.
    let mut models = std::iter::once(last).chain(turn).map(|item| item.meta.model.as_str());
    let model = models.find(|model| !model.is_empty() && !model.starts_with('<')).unwrap_or("");
    // A turn the vendor started by itself is known from its first output on, not from its start: a
    // time counted from there would be far short, so none is named.
    let unknown_start = turn.iter().any(|item| item.turn_origin == VENDOR_ORIGIN);
    let millis = if unknown_start { 0 } else { worked_millis(turn) };
    let label = turn_meta_label(model, millis, tokens);
    (!label.is_empty()).then(|| (last.id.clone(), label))
}

/// A token count short enough for a footer: `850`, `1.2k`, `12k`, `1.5M`.
pub(crate) fn compact_count(count: i64) -> String {
    match count {
        ..=0 => String::new(),
        1..=999 => count.to_string(),
        1000..=9999 => format!("{}k", trim_tenth(((count + 50) / 100) as f64 / 10.0)),
        10_000..=999_999 => format!("{}k", (count + 500) / 1000),
        _ => format!("{}M", trim_tenth((count.saturating_add(50_000) / 100_000) as f64 / 10.0)),
    }
}

fn turn_meta_label(model: &str, duration_millis: i64, tokens: i64) -> String {
    let duration = if duration_millis > 0 { format_duration(duration_millis) } else { String::new() };
    let tokens = if tokens > 0 { format!("{} tokens", compact_count(tokens)) } else { String::new() };
    join_non_empty(&[&first(&[model]), &duration, &tokens], " \u{b7} ")
}
