//! One row of the sidebar tree (FUG-406): workspace header, team lead, member, lone session and "Show more". A closed
//! session is drawn a little quieter than the others (FUG-690): its title muted and its mark faded, and its status
//! line says "closed", so that it is not told by colour alone. Presentation only: the store decides which rows exist
//! and what the host said about each; a click and a chevron are handed back through the callbacks.
//! Mirrors `TreeRow` and `rowParts` in `desktop/src/renderer/frame/SessionTree.tsx`.

use crate::pull_face;
use fugue_store::{Row, RowKind, RowState, TreeRow, VendorKind};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, ClickEvent, FontWeight, MouseButton, MouseDownEvent, SharedString, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::px;
use ui_kit::{lucide, pill, state_dot, Chevron, Press, Tokens, ICON_SM, RADIUS_ROW, ROW_H, TEXT_BODY, TEXT_CAPTION, TEXT_SM};

/// The pointer entered (`true`) or left a session's row.
pub type OnHover = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;
/// A click on the row.
pub type OnRow = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
/// A press on the chevron.
pub type OnChevron = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App) + 'static>;

/// How far each level of the tree steps in.
const INDENT: f32 = 14.0;
const CHEVRON: f32 = 12.0;
/// How much of its leading mark a closed session keeps.
const QUIET_MARK: f32 = 0.5;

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

/// A member's second line: the host's status line and the model.
pub(crate) fn member_line(session: &TreeRow) -> String {
    if session.model.is_empty() {
        session.status_line.clone()
    } else {
        format!("{} · {}", session.status_line, session.model)
    }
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

fn status_line(key: &str, state: RowState, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    h_flex()
        .gap_1()
        .items_center()
        .min_w_0()
        .text_size(px(TEXT_CAPTION))
        .text_color(t.fg_muted)
        .child(dot(key, state, cx))
        .child(div().truncate().child(text.into()))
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
    icon: AnyElement,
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
    let plain = |icon: AnyElement, primary: SharedString, secondary: Option<AnyElement>, trailing: Option<AnyElement>| Parts {
        icon,
        primary,
        secondary,
        trailing,
        emphasis: Emphasis::Plain,
    };
    match &row.kind {
        RowKind::Workspace { name, stale, .. } => Parts {
            icon: lucide(Lucide::FolderGit2, ICON_SM, cx).into_any_element(),
            primary: name.clone().into(),
            secondary: None,
            // The last read failed: what is listed may be out of date.
            trailing: stale.then(|| div().text_size(px(TEXT_CAPTION)).text_color(t.fg_subtle).child("couldn't refresh").into_any_element()),
            emphasis: Emphasis::Workspace,
        },
        RowKind::Lead { session, member_count, combined } => {
            let role = if session.role_name.is_empty() { "lead" } else { session.role_name.as_str() };
            let line = format!("{role} · {} · {}", members_label(*member_count), state_label(*combined));
            plain(
                lucide(Lucide::Users, ICON_SM, cx).into_any_element(),
                session.title.clone().into(),
                Some(status_line(&row.key, *combined, line, cx)),
                trail(&row.key, session, cx),
            )
        }
        RowKind::Member(session) => plain(
            vendor_mark(session.vendor, cx),
            member_name(session).to_owned().into(),
            Some(status_line(&row.key, session.state, member_line(session), cx)),
            trail(&row.key, session, cx),
        ),
        RowKind::Session(session) => plain(
            lucide(Lucide::Bot, ICON_SM, cx).into_any_element(),
            session.title.clone().into(),
            Some(status_line(&row.key, session.state, session.status_line.clone(), cx)),
            trail(&row.key, session, cx),
        ),
        RowKind::Note(text) => {
            Parts { icon: div().into_any_element(), primary: (*text).into(), secondary: None, trailing: None, emphasis: Emphasis::Note }
        }
        RowKind::ShowMore { remaining, .. } => Parts {
            // As wide as a session's mark, so that the words stand under the titles.
            icon: div().w(px(ICON_SM)).into_any_element(),
            primary: format!("Show more · {remaining} older").into(),
            secondary: None,
            trailing: None,
            emphasis: Emphasis::Plain,
        },
    }
}

/// True for the rows that are not sessions: their one line is quiet (muted) and not a heading.
fn is_section(kind: &RowKind) -> bool {
    matches!(kind, RowKind::ShowMore { .. } | RowKind::Note(_))
}

/// Whether the title is muted: a closed session's, unless it is the selected one.
fn title_muted(kind: &RowKind, selected: bool) -> bool {
    is_section(kind) || (kind.closed() && !selected)
}

/// Draws one row. `look.cursor` rings the row only when the caller says the list has focus.
pub fn row_element(row: &Row, look: RowLook, on_row: OnRow, on_chevron: OnChevron, on_hover: OnHover, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let (fg, muted, hover, wash, ring) = (t.fg, t.fg_muted, t.fill_soft, t.selected_wash, t.row_cursor());
    let Parts { icon, primary, secondary, trailing, emphasis } = parts(row, cx);
    let section = is_section(&row.kind);
    // A row that cannot fold keeps the chevron's width, so its icon lines up with the icons of the rows that can.
    let spacer =
        (row.expanded.is_none() && !matches!(row.kind, RowKind::Note(_))).then(|| div().w(px(CHEVRON)).flex_shrink_0().into_any_element());
    let chevron = row.expanded.map(|open| {
        div()
            .id(SharedString::from(format!("chev-{}", row.key)))
            .flex_shrink_0()
            .cursor_pointer()
            .child(Chevron::new(open, look.press, CHEVRON))
            // A press here folds the row and stops there, so the row behind it does not also act.
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                cx.stop_propagation();
                on_chevron(event, window, cx);
            })
            .into_any_element()
    });
    let (title_size, weight, title_color) = match emphasis {
        Emphasis::Workspace => (TEXT_BODY, FontWeight::SEMIBOLD, fg),
        Emphasis::Plain if section => (TEXT_SM, FontWeight::NORMAL, muted),
        Emphasis::Plain => (TEXT_BODY, FontWeight::NORMAL, fg),
        Emphasis::Note => (TEXT_SM, FontWeight::NORMAL, t.fg_subtle),
    };
    let title_color = if title_muted(&row.kind, look.selected) { muted } else { title_color };
    let icon = div().flex_shrink_0().when(row.kind.closed(), |el| el.opacity(QUIET_MARK)).child(icon);
    let titled = matches!(row.kind, RowKind::Session(_) | RowKind::Lead { .. } | RowKind::Member(_));
    h_flex()
        .id(SharedString::from(row.key.clone()))
        .w_full()
        // A list longer than its column scrolls; its rows never shrink to fit.
        .flex_shrink_0()
        .min_h(px(ROW_H))
        .pl(px(8.0 + INDENT * row.depth as f32))
        .pr(px(8.0))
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
        .when(titled, |el| el.on_hover(on_hover))
        .when(look.selected, |el| el.bg(wash))
        .when(!look.selected, |el| el.hover(|style| style.bg(hover)))
        .child(
            h_flex().gap_2().items_center().flex_1().min_w_0().children(chevron).children(spacer).child(icon).child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(div().truncate().text_size(px(title_size)).font_weight(weight).text_color(title_color).child(primary))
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
    fn a_closed_session_is_quieter_until_it_is_selected() {
        let session = |closed| {
            RowKind::Session(TreeRow {
                session_id: "s".into(),
                title: "t".into(),
                vendor: VendorKind::Claude,
                model: String::new(),
                state: RowState::Closed,
                status_detail: String::new(),
                pending_count: 0,
                closed,
                closed_by_error: false,
                status_line: "closed · 2h".into(),
                role_name: String::new(),
                branch: String::new(),
                worktree_folder: String::new(),
                pull_count: 0,
                pull_state: Default::default(),
            })
        };
        assert!(title_muted(&session(true), false));
        assert!(!title_muted(&session(true), true));
        assert!(!title_muted(&session(false), false));
    }

    #[test]
    fn a_team_count_is_singular_for_one() {
        assert_eq!(members_label(1), "1 member");
        assert_eq!(members_label(2), "2 members");
        assert_eq!(members_label(0), "0 members");
    }

    #[test]
    fn the_card_says_where_a_session_runs_only_with_a_branch() {
        let place = |branch: &str, folder: &str| {
            place_line(&TreeRow {
                session_id: "s".into(),
                title: "t".into(),
                vendor: VendorKind::Claude,
                model: String::new(),
                state: RowState::Ready,
                status_detail: String::new(),
                pending_count: 0,
                closed: false,
                closed_by_error: false,
                status_line: String::new(),
                role_name: String::new(),
                branch: branch.into(),
                worktree_folder: folder.into(),
                pull_count: 0,
                pull_state: Default::default(),
            })
        };
        assert_eq!(place("feat", "feat-1").as_deref(), Some("feat · feat-1"));
        assert_eq!(place("main", "").as_deref(), Some("main"));
        assert_eq!(place("", "detached-tree"), None);
    }

    #[test]
    fn every_known_state_has_a_word_and_an_unknown_one_none() {
        assert_eq!(state_label(RowState::NeedsApproval), "needs you");
        assert_eq!(state_label(RowState::Unknown), "");
    }
}
