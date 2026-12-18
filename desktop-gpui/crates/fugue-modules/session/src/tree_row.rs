//! One row of the sidebar tree (FUG-406): workspace header, branch, team lead, member, lone session, the
//! `Closed · N` section, a closed session and "Show more". Presentation only: the store decides which rows exist
//! and what the host said about each; a click and a chevron are handed back through the callbacks.
//! Mirrors `TreeRow` and `rowParts` in `desktop/src/renderer/frame/SessionTree.tsx`.

use fugue_kit::{lucide, pill, Tokens, ICON_SM, RADIUS_ROW};
use fugue_store::{Row, RowKind, RowState, TreeRow, VendorKind};
use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, ClickEvent, FontWeight, MouseButton, MouseDownEvent, SharedString, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

/// A click on the row.
pub type OnRow = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
/// A press on the chevron.
pub type OnChevron = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App) + 'static>;

/// Rows are at least this high, so a one-line row is as tall as a control (`CONTROL_H_COMPACT`).
const ROW_MIN_H: f32 = 32.0;
/// How far each level of the tree steps in.
const INDENT: f32 = 14.0;
const CHEVRON: f32 = 12.0;

/// How a row is shown: the selected session, and the row the keyboard stands on (ringed only while the list has focus).
#[derive(Clone, Copy)]
pub struct RowLook {
    pub selected: bool,
    pub cursor: bool,
}

/// The word for a state, as the status line says it.
pub fn state_label(state: RowState) -> &'static str {
    match state {
        RowState::Ready => "ready",
        RowState::Running => "running",
        RowState::NeedsApproval => "needs approval",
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

fn mark_letter(vendor: VendorKind) -> Option<&'static str> {
    match vendor {
        VendorKind::Claude => Some("C"),
        VendorKind::Codex => Some("X"),
        VendorKind::Agy => Some("A"),
        VendorKind::Other => None,
    }
}

/// The dot before a status line: one colour per state, and the same colour for the same state everywhere.
fn dot(state: RowState, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let color = match state {
        RowState::Ready => t.status_success,
        RowState::Running => t.status_info,
        RowState::NeedsApproval | RowState::Waiting => t.status_warning,
        RowState::Failed => t.status_danger,
        RowState::Closed | RowState::Unknown => t.fg_subtle,
    };
    div().size(px(6.0)).flex_shrink_0().rounded_full().bg(color).into_any_element()
}

fn status_line(state: RowState, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    h_flex()
        .gap_1()
        .items_center()
        .min_w_0()
        .text_size(px(11.0))
        .text_color(t.fg_muted)
        .child(dot(state, cx))
        .child(div().truncate().child(text.into()))
        .into_any_element()
}

fn vendor_mark(vendor: VendorKind, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    match mark_letter(vendor) {
        Some(letter) => div()
            .size(px(16.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(t.fill_soft)
            .text_size(px(9.0))
            .text_color(t.fg_muted)
            .child(letter)
            .into_any_element(),
        None => lucide(Lucide::Bot, ICON_SM, cx).into_any_element(),
    }
}

/// What trails a session row: the requests waiting for the user, else a failure.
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
    icon: AnyElement,
    primary: SharedString,
    secondary: Option<AnyElement>,
    trailing: Option<AnyElement>,
    strong: bool,
}

fn parts(row: &Row, cx: &App) -> Parts {
    let t = Tokens::of(cx);
    let plain = |icon: AnyElement, primary: SharedString, secondary: Option<AnyElement>, trailing: Option<AnyElement>| Parts {
        icon,
        primary,
        secondary,
        trailing,
        strong: false,
    };
    match &row.kind {
        RowKind::Workspace { name, .. } => Parts {
            icon: lucide(Lucide::FolderGit2, ICON_SM, cx).into_any_element(),
            primary: name.clone().into(),
            secondary: None,
            trailing: None,
            strong: true,
        },
        RowKind::Branch { branch, worktree_folder, session_count } => Parts {
            icon: lucide(Lucide::GitBranch, ICON_SM, cx).into_any_element(),
            primary: branch.clone().into(),
            secondary: (!worktree_folder.is_empty())
                .then(|| div().truncate().text_size(px(11.0)).text_color(t.fg_muted).child(worktree_folder.clone()).into_any_element()),
            trailing: Some(div().text_size(px(11.0)).text_color(t.fg_subtle).child(session_count.to_string()).into_any_element()),
            strong: true,
        },
        RowKind::Lead { session, member_count, combined } => {
            let role = if session.role_name.is_empty() { "lead" } else { session.role_name.as_str() };
            let line = format!("{role} · {} · {}", members_label(*member_count), state_label(*combined));
            plain(
                lucide(Lucide::Users, ICON_SM, cx).into_any_element(),
                session.title.clone().into(),
                Some(status_line(*combined, line, cx)),
                chip(session, cx),
            )
        }
        RowKind::Member(session) => {
            let primary = if session.role_name.is_empty() { session.title.clone() } else { session.role_name.clone() };
            let line = if session.model.is_empty() {
                session.status_line.clone()
            } else {
                format!("{} · {}", session.status_line, session.model)
            };
            plain(vendor_mark(session.vendor, cx), primary.into(), Some(status_line(session.state, line, cx)), chip(session, cx))
        }
        RowKind::Session(session) | RowKind::Closed(session) => plain(
            lucide(Lucide::Bot, ICON_SM, cx).into_any_element(),
            session.title.clone().into(),
            Some(status_line(session.state, session.status_line.clone(), cx)),
            chip(session, cx),
        ),
        RowKind::ClosedFold { count, .. } => Parts {
            icon: div().into_any_element(),
            primary: format!("Closed · {count}").into(),
            secondary: None,
            trailing: None,
            strong: false,
        },
        RowKind::ShowMore { remaining, .. } => Parts {
            icon: div().into_any_element(),
            primary: format!("Show more · {remaining} left").into(),
            secondary: None,
            trailing: None,
            strong: false,
        },
    }
}

/// True for the rows that are not sessions: their one line is quiet (12 px, muted) unless they head a group.
fn is_section(kind: &RowKind) -> bool {
    matches!(kind, RowKind::ClosedFold { .. } | RowKind::ShowMore { .. })
}

/// Draws one row. `look.cursor` rings the row only when the caller says the list has focus.
pub fn row_element(row: &Row, look: RowLook, on_row: OnRow, on_chevron: OnChevron, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let (fg, muted, hover, wash, ring, clear) = (t.fg, t.fg_muted, t.fill_soft, t.selected_wash, t.row_cursor, t.clear);
    let Parts { icon, primary, secondary, trailing, strong } = parts(row, cx);
    let section = is_section(&row.kind);
    // A row that cannot fold keeps the chevron's width, so its icon lines up with the icons of the rows that can.
    let spacer = (row.expanded.is_none() && !section).then(|| div().w(px(CHEVRON)).flex_shrink_0().into_any_element());
    let chevron = row.expanded.map(|open| {
        div()
            .id(SharedString::from(format!("chev-{}", row.key)))
            .flex_shrink_0()
            .cursor_pointer()
            .child(lucide(if open { Lucide::ChevronDown } else { Lucide::ChevronRight }, CHEVRON, cx))
            // A press here folds the row and stops there, so the row behind it does not also act.
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                cx.stop_propagation();
                on_chevron(event, window, cx);
            })
            .into_any_element()
    });
    let title_size = if strong || section { 12.0 } else { 13.0 };
    h_flex()
        .id(SharedString::from(row.key.clone()))
        .w_full()
        // A list longer than its column scrolls; its rows never shrink to fit.
        .flex_shrink_0()
        .min_h(px(ROW_MIN_H))
        .pl(px(8.0 + INDENT * row.depth as f32))
        .pr(px(8.0))
        .py_1()
        .gap_2()
        .items_center()
        .justify_between()
        .rounded(px(RADIUS_ROW))
        .border_1()
        .border_color(if look.cursor { ring } else { clear })
        .cursor_pointer()
        .on_click(on_row)
        .when(look.selected, |el| el.bg(wash))
        .when(!look.selected, |el| el.hover(|style| style.bg(hover)))
        .child(
            h_flex().gap_2().items_center().flex_1().min_w_0().children(chevron).children(spacer).child(icon).child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(title_size))
                            .font_weight(if strong { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                            .text_color(if section { muted } else { fg })
                            .child(primary),
                    )
                    .children(secondary),
            ),
        )
        .children(trailing.map(|el| div().flex_shrink_0().child(el)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_team_count_is_singular_for_one() {
        assert_eq!(members_label(1), "1 member");
        assert_eq!(members_label(2), "2 members");
        assert_eq!(members_label(0), "0 members");
    }

    #[test]
    fn every_known_state_has_a_word_and_an_unknown_one_none() {
        assert_eq!(state_label(RowState::NeedsApproval), "needs approval");
        assert_eq!(state_label(RowState::Unknown), "");
    }
}
