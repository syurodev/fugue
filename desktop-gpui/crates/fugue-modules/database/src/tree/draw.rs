//! What is inside a row of the tree. The list draws the indent, the chevron, the selection and the cursor.

use fugue_store::DbEngine;
use gpui::prelude::*;
use gpui::{div, AnyElement, App, ClickEvent, FontWeight, SharedString, WeakEntity};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, color_dot, lucide, px, row_icon_button, shown_file_name, spinner, ButtonKind, ControlSize, RowState, Tokens, ICON_SM,
    TEXT_BODY, TEXT_SM,
};

use super::row::{folder, grouped, Connection, Failed, Fix, Kind, Node, Row};
use super::{DatabaseTree, Drawn};
use crate::chip::env_chip;
use crate::engines::engine;

const DOT: f32 = 8.0;
const ONE_LINE: f32 = 20.0;
/// The widest the label of a row is: less than elsewhere, so that a long one of the user's own leaves the name its room.
const ROW_CHIP: f32 = 64.0;
/// What of a long label still says something. With less room than that it is not drawn at all.
const CHIP_MIN: f32 = 48.0;
/// A label this short (dev, uat, stg, prod) says where a press goes and is never cut; a longer one gives way.
const SHORT_LABEL: usize = 5;
/// What a name keeps in a narrow sidebar: the label and the words beside it are cut first.
const NAME_MIN: f32 = 56.0;

/// One line: an icon, a name that is cut where there is no room, and what stands after it.
fn line() -> gpui::Div {
    h_flex().w_full().min_w_0().gap_1p5().items_center()
}

fn icon(name: Lucide, cx: &App) -> gpui::Div {
    let muted = Tokens::of(cx).icon_muted;
    div().flex_shrink_0().child(lucide(name, ICON_SM, cx).text_color(muted))
}

/// A mark whose meaning is in its tooltip and its label.
fn mark(id: &'static str, name: Lucide, words: SharedString, cx: &App) -> AnyElement {
    let said = words.clone();
    let shown = icon(name, cx).debug_selector(move || format!("db-mark-{id}")).id(id).aria_label(words);
    shown.tooltip(move |window, cx| Tooltip::new(said.clone()).build(window, cx)).into_any_element()
}

/// The name, cut with an ellipsis and whole in its tooltip.
fn named(shown: SharedString, tooltip: SharedString, ink: gpui::Hsla) -> impl IntoElement {
    let cut = div().min_w_0().truncate().text_size(px(TEXT_BODY)).text_color(ink).child(shown);
    div().id("name").flex_1().min_w(px(NAME_MIN)).child(cut).tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
}

fn busy_mark(busy: bool, cx: &App) -> Option<AnyElement> {
    let muted = Tokens::of(cx).fg_muted;
    busy.then(|| div().flex_shrink_0().child(spinner(ICON_SM, muted)).into_any_element())
}

/// Where the engine's icon stands: it, or what is going on with the connection, so that neither takes room from
/// the name or lies under the More button.
fn lead(c: &Connection, marked: bool, engine_mark: Lucide, cx: &App) -> AnyElement {
    if let Some(spinning) = busy_mark(c.busy, cx) {
        return div().flex_shrink_0().debug_selector(|| "db-mark-busy".into()).child(spinning).into_any_element();
    }
    match marked {
        true => mark("form-open", Lucide::Pencil, "Open in the form".into(), cx),
        false => icon(engine_mark, cx).into_any_element(),
    }
}

/// The name and the label. A long label that has no room for a useful part of itself wraps out of sight whole;
/// the name's tooltip and the spoken label still say it.
fn name_and_label(c: &Connection, tooltip: SharedString, key: &SharedString, cx: &App) -> Vec<AnyElement> {
    let name = named(c.name.shown.clone(), tooltip, Tokens::of(cx).fg).into_any_element();
    if c.env.is_empty() {
        return vec![name];
    }
    let chip = env_chip(SharedString::from(format!("env:{key}")), &c.env, cx);
    let held = div().max_w(px(ROW_CHIP)).child(chip);
    if c.env.chars().count() <= SHORT_LABEL {
        return vec![name, held.flex_shrink_0().into_any_element()];
    }
    let wrapping = h_flex().flex_1().min_w_0().h(px(ONE_LINE)).flex_wrap().items_center().gap_x_1p5().overflow_hidden();
    vec![wrapping.child(name).child(held.min_w(px(CHIP_MIN))).into_any_element()]
}

fn connection(c: &Connection, marked: bool, tree: &WeakEntity<DatabaseTree>, state: &RowState, cx: &App) -> AnyElement {
    let key = state.row.key.clone();
    let known = (c.engine != DbEngine::Unknown).then(|| engine(c.engine));
    let mut tooltip = match known {
        Some(engine) => format!("{} ({})", c.name.shown, engine.label),
        None => c.name.shown.to_string(),
    };
    if !c.env.is_empty() {
        tooltip = format!("{tooltip} \u{b7} {}", shown_file_name(&c.env));
    }
    let (tree, opened_from) = (tree.clone(), key.clone());
    let label = SharedString::from(format!("More actions for {}", c.name.shown));
    let more =
        row_icon_button(SharedString::from(format!("more:{key}")), Lucide::Ellipsis, label, cx, move |event: &ClickEvent, window, cx| {
            // The row under it is not pressed too.
            cx.stop_propagation();
            let at = event.position();
            tree.update(cx, |tree, cx| tree.open_menu(&opened_from, at, window, cx)).ok();
        })
        .tab_stop(state.cursor);
    let more = div().flex_shrink_0().opacity(if state.cursor { 1.0 } else { 0.0 }).group_hover(key.clone(), |s| s.opacity(1.0)).child(more);
    let engine_mark = known.map_or(Lucide::Database, |engine| engine.icon);
    line()
        .child(div().flex_shrink_0().size(px(DOT)).child(color_dot(&c.color, DOT)))
        .child(lead(c, marked, engine_mark, cx))
        .children(name_and_label(c, tooltip.into(), &key, cx))
        .child(more.debug_selector({
            let key = key.clone();
            move || format!("db-more-{key}")
        }))
        .into_any_element()
}

fn node(n: &Node, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let schema = matches!(n.node, fugue_store::DbNodeKey::Schema { .. });
    let shown = n.name.shown.clone();
    let line = line().child(icon(if schema { Lucide::Folder } else { Lucide::Database }, cx));
    if n.blocked {
        // The server's note, where it sent one, is what the lock tells: said once.
        let why = n.note.clone().unwrap_or_else(|| "This user may not use this schema.".into());
        return line.child(unusable(shown, cx)).child(mark("blocked", Lucide::Lock, why, cx)).into_any_element();
    }
    line.child(named(shown.clone(), shown, t.fg))
        .children(n.note.clone().map(|note| mark("note", Lucide::TriangleAlert, note, cx)))
        .children(busy_mark(n.busy, cx))
        .into_any_element()
}

/// The name of what may not be used, and "No access" after it. Where there is no room for both, the words wrap out
/// of sight whole, so that the name is not cut for them and they are never half a word; the lock still says it.
fn unusable(shown: SharedString, cx: &App) -> impl IntoElement {
    let muted = Tokens::of(cx).fg_muted;
    let tooltip = shown.clone();
    let name = div().id("name").flex_grow(1.0).max_w_full().min_w_0().truncate().text_size(px(TEXT_BODY)).text_color(muted);
    let name = name.child(shown).tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx));
    let words = div().flex_shrink_0().text_size(px(TEXT_SM)).text_color(muted).child("No access");
    h_flex().flex_1().min_w_0().h(px(ONE_LINE)).flex_wrap().items_center().gap_x_1p5().overflow_hidden().child(name).child(words)
}

/// A read that failed: why, and the one thing that may put it right.
fn failed(f: &Failed, tree: &WeakEntity<DatabaseTree>, state: &RowState, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let key = state.row.key.clone();
    let words = match f.fix {
        Fix::Retry => "Retry",
        Fix::Password => "Enter Password\u{2026}",
        Fix::Edit => "Edit\u{2026}",
    };
    let (tree, pressed) = (tree.clone(), key.clone());
    let fix = button(SharedString::from(format!("fix:{key}")), words, ButtonKind::Secondary, ControlSize::Compact)
        // Enter on the row does the same, so Tab does not stop at every failure.
        .tab_stop(false)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            tree.update(cx, |tree, cx| tree.fix(&pressed, window, cx)).ok();
        });
    let why = line()
        .items_start()
        .child(icon(Lucide::CircleAlert, cx).text_color(t.status_danger))
        .child(div().flex_1().min_w_0().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(f.message.clone()));
    let below = h_flex().child(fix);
    v_flex().w_full().min_w_0().gap_1().py_0p5().child(why).child(below.debug_selector(move || format!("db-fix-{key}"))).into_any_element()
}

fn said(words: SharedString, cx: &App) -> AnyElement {
    let muted = Tokens::of(cx).fg_muted;
    div().w_full().min_w_0().text_size(px(TEXT_SM)).text_color(muted).child(words).into_any_element()
}

fn content(row: &Row, marked: Option<&str>, tree: &WeakEntity<DatabaseTree>, state: &RowState, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    match &row.kind {
        Kind::Group(title) => {
            let heading = div().text_size(px(TEXT_SM)).font_weight(FontWeight::MEDIUM).text_color(t.fg_muted).truncate();
            heading.w_full().min_w_0().pt_1().child(title.clone()).into_any_element()
        }
        Kind::Connection(c) => connection(c, marked == Some(c.id.as_str()), tree, state, cx),
        Kind::Node(n) => node(n, cx),
        Kind::Folder { kind, count, .. } => {
            let (words, mark) = folder(*kind);
            let count = div().flex_shrink_0().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(grouped(*count));
            line().child(icon(mark, cx)).child(named(words.into(), words.into(), t.fg)).child(count).into_any_element()
        }
        Kind::Object(o) => line()
            .child(icon(folder(o.kind).1, cx))
            .child(named(o.name.shown.clone(), o.name.shown.clone(), t.fg))
            .children(o.note.clone().map(|note| mark("note", Lucide::TriangleAlert, note, cx)))
            .into_any_element(),
        Kind::Loading => line().child(spinner(ICON_SM, t.fg_muted)).child(said("Loading\u{2026}".into(), cx)).into_any_element(),
        Kind::Failed(f) => failed(f, tree, state, cx),
        Kind::Note(words) => said(words.clone(), cx),
    }
}

pub(crate) fn row(drawn: &Drawn, tree: &WeakEntity<DatabaseTree>, state: &RowState, cx: &App) -> AnyElement {
    let Some(row) = drawn.row(&state.row.key) else { return div().into_any_element() };
    let key = row.key.clone();
    let inside = content(row, drawn.marked.as_deref(), tree, state, cx);
    // The room on the right is the scrollbar's, which lies over the rows.
    div().w_full().min_w_0().pr_1p5().child(inside).debug_selector(move || format!("db-row-{key}")).into_any_element()
}
