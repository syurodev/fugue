//! What is inside a row of the tree. The list draws the indent, the chevron, the selection and the cursor.

use fugue_store::DbEngine;
use gpui::prelude::*;
use gpui::{div, AnyElement, App, ClickEvent, FontWeight, SharedString, WeakEntity};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, color_dot, lucide, px, row_icon_button, spinner, ButtonKind, ControlSize, RowState, Tokens, ICON_SM, TEXT_BODY, TEXT_SM,
};

use super::row::{folder, Connection, Failed, Fix, Kind, Node, Row};
use super::{DatabaseTree, Drawn};
use crate::chip::env_chip;
use crate::engines::engine;

const DOT: f32 = 8.0;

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
    div().id("name").flex_1().min_w_0().child(cut).tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
}

fn busy_mark(busy: bool, cx: &App) -> Option<AnyElement> {
    let muted = Tokens::of(cx).fg_muted;
    busy.then(|| div().flex_shrink_0().child(spinner(ICON_SM, muted)).into_any_element())
}

fn connection(c: &Connection, marked: bool, tree: &WeakEntity<DatabaseTree>, state: &RowState, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let key = state.row.key.clone();
    let known = (c.engine != DbEngine::Unknown).then(|| engine(c.engine));
    let tooltip = match known {
        Some(engine) => SharedString::from(format!("{} ({})", c.name.shown, engine.label)),
        None => c.name.shown.clone(),
    };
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
        .child(icon(engine_mark, cx))
        .child(named(c.name.shown.clone(), tooltip, t.fg))
        .children(marked.then(|| mark("form-open", Lucide::Pencil, "Open in the form".into(), cx)))
        .children(busy_mark(c.busy, cx))
        .when(!c.env.is_empty(), |line| {
            let chip = env_chip(SharedString::from(format!("env:{key}")), &c.env, cx);
            line.child(div().flex_shrink_0().child(chip))
        })
        .child(more.debug_selector(move || format!("db-more-{key}")))
        .into_any_element()
}

fn node(n: &Node, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let schema = matches!(n.node, fugue_store::DbNodeKey::Schema { .. });
    let shown = n.name.shown.clone();
    line()
        .child(icon(if schema { Lucide::Folder } else { Lucide::Database }, cx))
        .child(named(shown.clone(), shown, if n.blocked { t.fg_muted } else { t.fg }))
        .children(n.note.clone().map(|note| mark("note", Lucide::TriangleAlert, note, cx)))
        .when(n.blocked, |line| {
            let words = div().flex_shrink_0().text_size(px(TEXT_SM)).text_color(t.fg_muted).child("No access");
            let lock = mark("blocked", Lucide::Lock, "This user may not use this schema.".into(), cx);
            line.child(lock).child(words)
        })
        .children(busy_mark(n.busy, cx))
        .into_any_element()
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
            let count = div().flex_shrink_0().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(count.to_string());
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
    div().w_full().min_w_0().child(inside).debug_selector(move || format!("db-row-{key}")).into_any_element()
}
