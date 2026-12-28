//! One row of the sidebar tree (FUG-406): workspace header, team lead, member, lone session and "Show more". A
//! session with nothing going on (ready or closed, FUG-692) has no dot and no word for it: its second line is the age
//! of its last activity. A session's icon stands in the column of the workspace's chevron and its title in that of the
//! workspace's folder. Presentation only: the store decides which rows exist
//! and what the host said about each; a click and a chevron are handed back through the callbacks.
//! Mirrors `TreeRow` and `rowParts` in `desktop/src/renderer/frame/SessionTree.tsx`.

use crate::pull_face;
use fugue_store::{Row, RowKind, RowState, TreeRow, VendorKind};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, ClickEvent, Div, FontWeight, MouseButton, MouseDownEvent, Role, SharedString, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::px;
use ui_kit::{
    chevron_slot, lucide, pill, state_dot, Press, Tokens, ICON_SM, RADIUS_ROW, ROW_BUTTON, ROW_H, ROW_PAD, TEXT_BODY, TEXT_CAPTION,
    TEXT_SM, TREE_STEP,
};

/// The pointer entered (`true`) or left a session's row.
pub type OnHover = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;
/// A click on the row.
pub type OnRow = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
/// A press on the chevron.
pub type OnChevron = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App) + 'static>;

/// How a row is shown: the selected session, and the row the keyboard stands on (ringed only while the list has focus).
#[derive(Clone, Copy)]
pub struct RowLook {
    pub selected: bool,
    pub cursor: bool,
    /// When the user last folded or unfolded the row.
    pub press: Option<Press>,
}

/// What a member is called: its role, else its title.
pub(crate) fn member_name(session: &TreeRow) -> &str {
    if session.role_name.is_empty() {
        &session.title
    } else {
        &session.role_name
    }
}

/// The parts that say something, joined as a status line is.
fn joined(parts: &[&str]) -> String {
    parts.iter().copied().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// A member's second line: the host's status line and the model.
pub(crate) fn member_line(session: &TreeRow) -> String {
    joined(&[&session.status_line, &session.model])
}

/// A lead's second line: its role, its team's size and, while the team is at something, what.
fn lead_line(session: &TreeRow, members: u32, combined: RowState) -> String {
    let role = if session.role_name.is_empty() { "lead" } else { session.role_name.as_str() };
    let state = if combined.idle() { "" } else { state_label(combined) };
    joined(&[role, &members_label(members), state])
}

/// Where a session runs: its branch, and the folder of its linked worktree. `None` with no known branch.
pub(crate) fn place_line(session: &TreeRow) -> Option<String> {
    match (session.branch.as_str(), session.worktree_folder.as_str()) {
        ("", _) => None,
        (branch, "") => Some(branch.to_owned()),
        (branch, folder) => Some(format!("{branch} · {folder}")),
    }
}

/// The word for a state, as the status line says it.
pub fn state_label(state: RowState) -> &'static str {
    match state {
        RowState::Ready => "ready",
        RowState::Running => "running",
        RowState::NeedsApproval => "needs you",
        RowState::Waiting => "waiting",
        RowState::Failed => "failed",
        RowState::Closed => "closed",
        RowState::Unknown => "",
    }
}

/// The members of a team, in words.
pub fn members_label(count: u32) -> String {
    if count == 1 {
        "1 member".to_owned()
    } else {
        format!("{count} members")
    }
}

pub(crate) fn mark_letter(vendor: VendorKind) -> Option<&'static str> {
    match vendor {
        VendorKind::Claude => Some("C"),
        VendorKind::Codex => Some("X"),
        VendorKind::Agy => Some("A"),
        VendorKind::Other => None,
    }
}

/// The dot before a status line: one colour per state, and the same colour for the same state everywhere.
fn dot(key: &str, state: RowState, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let color = match state {
        RowState::Ready => t.status_success,
        RowState::Running => t.status_info,
        RowState::NeedsApproval | RowState::Waiting => t.status_warning,
        RowState::Failed => t.status_danger,
        RowState::Closed | RowState::Unknown => t.fg_subtle,
    };
    state_dot(SharedString::from(format!("dot:{key}")), state as u8, color).into_any_element()
}

/// The second line of a row. It keeps its height with nothing to say, so that no row moves when a session starts or
/// stops.
fn status_line(key: &str, state: RowState, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let text: SharedString = text.into();
    let text = if text.is_empty() { "\u{a0}".into() } else { text };
    h_flex()
        .gap_1()
        .items_center()
        .min_w_0()
        .text_size(px(TEXT_CAPTION))
        .text_color(t.fg_muted)
        .children((!state.idle()).then(|| dot(key, state, cx)))
        .child(div().truncate().child(text))
        .into_any_element()
}

fn vendor_mark(vendor: VendorKind, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    match mark_letter(vendor) {
        Some(letter) => div()
            .size(px(18.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(t.fill_soft)
            .text_size(px(TEXT_CAPTION))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.fg)
            .child(letter)
            .into_any_element(),
        None => lucide(Lucide::Bot, ICON_SM, cx).into_any_element(),
    }
}

/// What trails a session row: the mark of its pull requests, then the requests waiting for the user or a failure.
fn trail(key: &str, row: &TreeRow, cx: &App) -> Option<AnyElement> {
    let (mark, chip) = (pull_face::mark(key, row.pull_count, row.pull_state, cx), chip(row, cx));
    (mark.is_some() || chip.is_some()).then(|| h_flex().gap_1().items_center().children(mark).children(chip).into_any_element())
}

/// The requests waiting for the user, else a failure.
fn chip(row: &TreeRow, cx: &App) -> Option<AnyElement> {
    let t = Tokens::of(cx);
    if row.pending_count > 0 {
        return Some(pill(row.pending_count.to_string(), t.tone_warning.bg, t.tone_warning.fg, cx).into_any_element());
    }
    (row.state == RowState::Failed || row.closed_by_error)
        .then(|| pill("failed", t.tone_danger.bg, t.tone_danger.fg, cx).into_any_element())
}

/// The parts of a row: leading icon, the two lines, what trails.
struct Parts {
    /// `None` for a lead, whose chevron stands in the icon's place.
    icon: Option<AnyElement>,
    primary: SharedString,
    secondary: Option<AnyElement>,
    trailing: Option<AnyElement>,
    emphasis: Emphasis,
}

/// How a row's title reads: a workspace is a heading, the rest plain text.
#[derive(Clone, Copy, PartialEq)]
enum Emphasis {
    Workspace,
    Plain,
    Note,
}

fn parts(row: &Row, cx: &App) -> Parts {
    let t = Tokens::of(cx);
    let plain = |icon: Option<AnyElement>, primary: SharedString, secondary: Option<AnyElement>, trailing: Option<AnyElement>| Parts {
        icon,
        primary,
        secondary,
        trailing,
        emphasis: Emphasis::Plain,
    };
    match &row.kind {
        RowKind::Workspace { name, stale, .. } => Parts {
            icon: Some(lucide(Lucide::FolderGit2, ICON_SM, cx).into_any_element()),
            primary: name.clone().into(),
            secondary: None,
            // The last read failed: what is listed may be out of date.
            trailing: stale.then(|| div().text_size(px(TEXT_CAPTION)).text_color(t.fg_subtle).child("couldn't refresh").into_any_element()),
            emphasis: Emphasis::Workspace,
        },
        RowKind::Lead { session, member_count, combined } => plain(
            None,
            session.title.clone().into(),
            Some(status_line(&row.key, *combined, lead_line(session, *member_count, *combined), cx)),
            trail(&row.key, session, cx),
        ),
        RowKind::Member(session) => plain(
            Some(vendor_mark(session.vendor, cx)),
            member_name(session).to_owned().into(),
            Some(status_line(&row.key, session.state, member_line(session), cx)),
            trail(&row.key, session, cx),
        ),
        RowKind::Session(session) => plain(
            Some(lucide(Lucide::Bot, ICON_SM, cx).into_any_element()),
            session.title.clone().into(),
            Some(status_line(&row.key, session.state, session.status_line.clone(), cx)),
            trail(&row.key, session, cx),
        ),
        RowKind::Note(text) => {
            Parts { icon: Some(slot()), primary: (*text).into(), secondary: None, trailing: None, emphasis: Emphasis::Note }
        }
        RowKind::ShowMore { remaining, .. } => Parts {
            // As wide as a session's mark, so that the words stand under the titles.
            icon: Some(slot()),
            primary: format!("Show more · {remaining}").into(),
            secondary: None,
            trailing: None,
            emphasis: Emphasis::Plain,
        },
    }
}

/// An empty icon's place.
fn slot() -> AnyElement {
    div().w(px(ICON_SM)).into_any_element()
}

/// What a screen reader says of a row: a lead is said to be one, and whether its team is open.
fn spoken(row: &Row) -> Option<String> {
    let said = match &row.kind {
        RowKind::Lead { session, member_count, combined } => {
            let open = if row.expanded == Some(true) { "expanded" } else { "collapsed" };
            format!("Team lead, {open}, {}, {}", session.title, lead_line(session, *member_count, *combined))
        }
        RowKind::Member(session) => format!("{}, {}", member_name(session), member_line(session)),
        RowKind::Session(session) => format!("{}, {}", session.title, session.status_line),
        _ => return None,
    };
    Some(said.trim_end_matches([',', ' ']).to_owned())
}

/// True for the rows that are not sessions: their one line is quiet (muted) and not a heading.
fn is_section(kind: &RowKind) -> bool {
    matches!(kind, RowKind::ShowMore { .. } | RowKind::Note(_))
}

/// Draws one row. `look.cursor` rings the row only when the caller says the list has focus. `action` is a button
/// over the end of the title and whether it shows; only then does the title give way to it.
pub fn row_element(
    row: &Row,
    look: RowLook,
    on_row: OnRow,
    on_chevron: OnChevron,
    on_hover: OnHover,
    action: Option<(AnyElement, bool)>,
    cx: &App,
) -> AnyElement {
    let t = Tokens::of(cx);
    let (fg, muted, hover, wash, ring) = (t.fg, t.fg_muted, t.fill_soft, t.selected_wash, t.row_cursor());
    let Parts { icon, primary, secondary, trailing, emphasis } = parts(row, cx);
    let section = is_section(&row.kind);
    let chevron = row.expanded.map(|open| {
        div()
            .id(SharedString::from(format!("chev-{}", row.key)))
            .flex_shrink_0()
            .cursor_pointer()
            .child(chevron_slot(open, look.press))
            // A press here folds the row and stops there, so the row behind it does not also act.
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                cx.stop_propagation();
                on_chevron(event, window, cx);
            })
            .into_any_element()
    });
    // A lead with nobody under it has no chevron and keeps its place.
    let icon = icon.or_else(|| chevron.is_none().then(slot)).map(|icon| div().flex_shrink_0().child(icon));
    let (title_size, weight, title_color) = match emphasis {
        Emphasis::Workspace => (TEXT_BODY, FontWeight::SEMIBOLD, fg),
        Emphasis::Plain if section => (TEXT_SM, FontWeight::NORMAL, muted),
        Emphasis::Plain => (TEXT_BODY, FontWeight::NORMAL, fg),
        Emphasis::Note => (TEXT_SM, FontWeight::NORMAL, t.fg_subtle),
    };
    let said = spoken(row);
    let titled = matches!(row.kind, RowKind::Session(_) | RowKind::Lead { .. } | RowKind::Member(_));
    h_flex()
        .id(SharedString::from(row.key.clone()))
        .when_some(said, |el, said| el.role(Role::TreeItem).aria_label(SharedString::from(said)))
        .w_full()
        // A list longer than its column scrolls; its rows never shrink to fit.
        .flex_shrink_0()
        .min_h(px(ROW_H))
        // A workspace and its sessions start in one column; a member stands one step further in.
        .pl(px(ROW_PAD + TREE_STEP * row.depth.saturating_sub(1) as f32))
        .pr(px(ROW_PAD))
        .py_1()
        .gap_2()
        .items_center()
        .justify_between()
        .rounded(px(RADIUS_ROW))
        // The border is always there (the ring at zero alpha when the row is not under the cursor), so a ring appearing does
        // not move the row. `pill_border` is a visible colour and cannot stand for "no border".
        .border_1()
        .border_color(if look.cursor { ring } else { ring.opacity(0.0) })
        .cursor_pointer()
        .on_click(on_row)
        // Its card says the full title, the pull requests and where it runs.
        .when(titled || action.is_some(), |el| el.on_hover(on_hover))
        .when(look.selected, |el| el.bg(wash))
        .when(!look.selected, |el| el.hover(|style| style.bg(hover)))
        .child(with_action(
            h_flex().gap_2().items_center().flex_1().min_w_0().children(chevron).children(icon).child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(div().truncate().text_size(px(title_size)).font_weight(weight).text_color(title_color).child(primary))
                    .children(secondary),
            ),
            action,
        ))
        .children(trailing.map(|el| div().flex_shrink_0().child(el)))
        .into_any_element()
}

/// The row's words, with the button over their end.
fn with_action(words: Div, action: Option<(AnyElement, bool)>) -> AnyElement {
    let Some((button, shown)) = action else { return words.into_any_element() };
    h_flex()
        .relative()
        .flex_1()
        .min_w_0()
        .child(words.when(shown, |el| el.pr(px(ROW_BUTTON + ROW_PAD))))
        .child(div().absolute().right_0().top_0().bottom_0().flex().items_center().child(button))
        .into_any_element()
}

#[cfg(test)]
#[path = "tree_row_tests.rs"]
mod tests;
