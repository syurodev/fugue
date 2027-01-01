//! The start screen: the connections of the workspace, Global ones first, each a row of a virtual list that
//! opens its form. What the rows show is worked out when the store or the workspace changes, not for each frame.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use fugue_store::{DatabaseState, DbConnection, DbEngine, DbScope, DbStatus, DbWithheld};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, FontWeight, SharedString, Subscription, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, color_dot, px, scale, shown_file_name, waiting_rows, watch_width, Banner, BannerTone, ButtonKind, ControlSize, EmptyState,
    ListEvent, ListRow, RowState, Tokens, VirtualList, TEXT_BODY, TEXT_SM,
};

use crate::chip::{env_chip, CHIP_MAX_W};
use crate::engines::engine;
use crate::slot::DatabaseSlot;
use crate::words::withheld_list;

const EMPTY: &str = "A connection holds a server, a user and how to reach it. Use a read-only role for connections an agent may use.";
/// The widest the list is drawn.
const LIST_MAX_W: f32 = 640.0;
const DOT: f32 = 10.0;
/// The columns at the end of a row, so that engines and labels each stand under one another.
const ENGINE_W: f32 = 84.0;
/// Under this width the engine is left out, so that the names can be read.
const NARROW_W: f32 = 420.0;

/// What one row of the list says.
#[derive(PartialEq)]
enum Line {
    Heading(SharedString),
    Connection { id: String, name: SharedString, color: String, engine: Option<&'static str>, label: String, withheld: bool },
}

type Lines = Rc<RefCell<HashMap<SharedString, Line>>>;

pub(crate) struct StartList {
    list: Entity<VirtualList>,
    lines: Lines,
    /// The keys in the order of the rows.
    order: Vec<SharedString>,
    /// The slot is too narrow for every column.
    narrow: Rc<Cell<bool>>,
}

fn draw(lines: &Lines, narrow: bool, state: &RowState, cx: &App) -> AnyElement {
    let lines = lines.borrow();
    let t = Tokens::of(cx);
    let (fg, muted) = (t.fg, t.fg_muted);
    match lines.get(&state.row.key) {
        Some(Line::Heading(words)) => {
            let heading = div().text_size(px(TEXT_SM)).font_weight(FontWeight::MEDIUM).text_color(muted).truncate().child(words.clone());
            heading.w_full().min_w_0().pt_2().into_any_element()
        }
        Some(Line::Connection { name, color, engine, label, withheld, .. }) => {
            let spoken = [Some(name.as_ref()), *engine, (!label.is_empty()).then_some(label.as_str())];
            let spoken = spoken.into_iter().flatten().collect::<Vec<_>>().join(", ");
            let ink = if *withheld { muted } else { fg };
            let column = |width: f32| div().w(px(width)).flex_shrink_0().min_w_0().overflow_hidden();
            h_flex()
                .id(state.row.key.clone())
                .aria_label(SharedString::from(spoken))
                .w_full()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(div().flex_shrink_0().size(px(DOT)).child(color_dot(color, DOT)))
                .child(div().flex_1().min_w_0().truncate().text_size(px(TEXT_BODY)).text_color(ink).child(name.clone()))
                .children((!narrow).then(|| column(ENGINE_W).text_size(px(TEXT_SM)).text_color(muted).children(*engine)))
                .child(
                    h_flex()
                        .when(!narrow, |cell| cell.w(px(CHIP_MAX_W)))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .when(!label.is_empty(), |cell| cell.child(env_chip("database-env", label, cx))),
                )
                .into_any_element()
        }
        None => div().into_any_element(),
    }
}

fn line_of(connection: &DbConnection, withheld: bool) -> Line {
    Line::Connection {
        id: connection.id.clone(),
        name: shown_file_name(&connection.name).into(),
        color: connection.color.clone(),
        engine: (connection.engine != DbEngine::Unknown).then(|| engine(connection.engine).label),
        label: connection.env_label.clone(),
        withheld,
    }
}

/// The two groups, each under its heading; an empty group is left out.
fn lines_of(state: &DatabaseState, workspace: &(String, SharedString)) -> Vec<(SharedString, Line)> {
    let withheld = state.is_withheld(&workspace.0);
    let named = match workspace.1.is_empty() {
        true => "Workspace".to_owned(),
        false => format!("Workspace \u{b7} {}", shown_file_name(&workspace.1)),
    };
    let mut out = Vec::new();
    for (scope_is_own, title) in [(false, "Global".to_owned()), (true, named)] {
        let mut group = state.connections(&workspace.0).filter(|c| (c.scope == DbScope::Workspace) == scope_is_own).peekable();
        if group.peek().is_none() {
            continue;
        }
        out.push((SharedString::from(format!("group:{scope_is_own}")), Line::Heading(title.into())));
        out.extend(group.map(|c| (SharedString::from(format!("connection:{}", c.id)), line_of(c, withheld))));
    }
    out
}

impl StartList {
    pub fn new(window: &mut Window, cx: &mut Context<DatabaseSlot>) -> (Self, Subscription) {
        let lines = Lines::default();
        let narrow = Rc::new(Cell::new(false));
        let (drawn, tight) = (lines.clone(), narrow.clone());
        let list = cx.new(|cx| VirtualList::new(move |state, _, cx| draw(&drawn, tight.get(), state, cx), window, cx));
        let opened = cx.subscribe_in(&list, window, |this, _, event: &ListEvent, window, cx| {
            if let ListEvent::Activate { key, .. } = event {
                this.activate(key, window, cx);
            }
        });
        (Self { list, lines, order: Vec::new(), narrow }, opened)
    }
}

/// Keeps the rows to what the slot has room for.
fn keep_narrow(list: Entity<VirtualList>, narrow: Rc<Cell<bool>>) -> impl IntoElement {
    watch_width(move |width, cx| {
        let tight = width.as_f32() / scale() < NARROW_W;
        let changed = narrow.replace(tight) != tight;
        if changed {
            list.update(cx, |_, cx| cx.notify());
        }
        changed
    })
}

impl DatabaseSlot {
    /// Brings the rows up to date with the store and the workspace in view.
    pub(crate) fn refresh_start(&mut self, cx: &mut Context<Self>) {
        let Some(start) = &mut self.start_list else { return };
        let next = lines_of(self.store.read(cx).state(), &self.workspace);
        let lines = start.lines.borrow();
        let same = next.len() == start.order.len()
            && next.iter().zip(&start.order).all(|((key, line), had)| key == had && lines.get(key) == Some(line));
        drop(lines);
        if same {
            return;
        }
        start.order = next.iter().map(|(key, _)| key.clone()).collect();
        let rows = next
            .iter()
            .map(|(key, line)| match line {
                Line::Heading(_) => ListRow::group(key.clone(), None).unselectable(),
                Line::Connection { withheld: true, .. } => ListRow::item(key.clone()).unselectable(),
                Line::Connection { .. } => ListRow::item(key.clone()),
            })
            .collect();
        *start.lines.borrow_mut() = next.into_iter().collect();
        start.list.update(cx, |list, cx| list.set_rows(rows, cx));
    }

    fn activate(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(start) = &self.start_list else { return };
        let id = match start.lines.borrow().get(key) {
            Some(Line::Connection { id, withheld: false, .. }) => id.clone(),
            _ => return,
        };
        self.open_form(Some(id), window, cx);
    }

    fn new_button(&self, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        button("database-new", "New Connection", ButtonKind::Primary, ControlSize::Compact)
            .disabled(disabled)
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_form(None, window, cx);
            }))
            .into_any_element()
    }

    fn retry_button(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        button(id, "Retry", ButtonKind::Secondary, ControlSize::Compact).on_click(cx.listener(|this, _, _, cx| this.read_list(cx)))
    }

    pub(crate) fn start(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let state = self.store.read(cx).state();
        let workspace = &self.workspace.0;
        let why = state.withheld(workspace);
        let withheld = why.is_some();
        let status = state.list_status(workspace).clone();
        let Some(start) = &self.start_list else { return div().into_any_element() };
        let (empty, list) = (start.order.is_empty(), start.list.clone());
        let width = keep_narrow(list.clone(), start.narrow.clone());

        let mut top = v_flex().w_full().flex_shrink_0().gap_1();
        match why {
            // A list that failed says why below, and offers the retry.
            Some(DbWithheld::Missing) if matches!(status, DbStatus::Failed(_)) => {}
            Some(why @ DbWithheld::Missing) => {
                let banner = Banner::new(BannerTone::Warning, withheld_list(why));
                top = top.child(banner.trailing(self.retry_button("database-details-retry", cx)));
            }
            Some(why @ DbWithheld::Loading) => top = top.child(Banner::new(BannerTone::Info, withheld_list(why))),
            Some(why @ DbWithheld::Locked) => top = top.child(Banner::new(BannerTone::Warning, withheld_list(why))),
            None => {}
        }
        if let DbStatus::Failed(failure) = &status {
            let retry = self.retry_button("database-list-retry", cx);
            top = top.child(Banner::new(BannerTone::Danger, failure.message).title("Connections").trailing(retry));
        }
        let column = v_flex().size_full().min_h_0().max_w(px(LIST_MAX_W)).mx_auto().gap_1().p_3();
        let column = if !empty {
            let fg = Tokens::of(cx).fg;
            let title = div().text_size(px(TEXT_BODY)).font_weight(FontWeight::MEDIUM).text_color(fg).child("Connections");
            let head = h_flex().w_full().flex_wrap().gap_2().items_center().justify_between().px_2();
            let head = head.child(title).child(self.new_button(withheld, cx));
            column.child(top.child(head)).child(div().w_full().flex_1().min_h_0().child(list))
        } else {
            let column = column.child(top);
            match status {
                DbStatus::Loading | DbStatus::NotRead if !withheld => {
                    column.child(waiting_rows("database-list-wait", "Reading the connections\u{2026}", cx))
                }
                DbStatus::Loaded => {
                    let state = EmptyState::new(Lucide::Database, "No database connections yet").description(EMPTY);
                    column.child(div().w_full().py_6().child(state.action(self.new_button(withheld, cx))))
                }
                _ => column,
            }
        };
        div().relative().flex_1().min_h_0().size_full().child(width).child(column).into_any_element()
    }
}
