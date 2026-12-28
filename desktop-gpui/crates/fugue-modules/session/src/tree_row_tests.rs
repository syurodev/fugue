//! The words of a row.

use super::*;

fn session(state: RowState, status_line: &str) -> TreeRow {
    TreeRow {
        session_id: "s".into(),
        title: "t".into(),
        vendor: VendorKind::Claude,
        model: String::new(),
        state,
        status_detail: String::new(),
        pending_count: 0,
        closed: state == RowState::Closed,
        closed_by_error: false,
        status_line: status_line.into(),
        role_name: String::new(),
        branch: String::new(),
        worktree_folder: String::new(),
        pull_count: 0,
        pull_state: Default::default(),
    }
}

fn row(kind: RowKind, expanded: Option<bool>) -> Row {
    Row { key: "w/s:s".into(), depth: 1, kind, expanded }
}

#[test]
fn an_idle_team_says_nothing_of_its_state() {
    let lead = session(RowState::Ready, "");
    for idle in [RowState::Ready, RowState::Closed] {
        assert_eq!(lead_line(&lead, 8, idle), "lead · 8 members");
    }
    assert_eq!(lead_line(&lead, 1, RowState::Running), "lead · 1 member · running");
}

#[test]
fn a_member_with_no_age_shows_no_stray_separator() {
    let mut member = session(RowState::Ready, "");
    member.model = "opus".into();
    assert_eq!(member_line(&member), "opus");
    member.status_line = "2h".into();
    assert_eq!(member_line(&member), "2h · opus");
}

#[test]
fn a_screen_reader_hears_the_rows_words_and_that_a_lead_is_one() {
    let kind = RowKind::Lead { session: session(RowState::Ready, ""), member_count: 2, combined: RowState::Running };
    for (open, word) in [(true, "expanded"), (false, "collapsed")] {
        let said = spoken(&row(kind.clone(), Some(open)));
        assert_eq!(said, Some(format!("Team lead, {word}, t, lead · 2 members · running")));
    }
    assert_eq!(spoken(&row(RowKind::Session(session(RowState::Ready, "2h")), None)).as_deref(), Some("t, 2h"));
    assert_eq!(spoken(&row(RowKind::Session(session(RowState::Ready, "")), None)).as_deref(), Some("t"));
    assert_eq!(spoken(&row(RowKind::Note("x"), None)), None);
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
        place_line(&TreeRow { branch: branch.into(), worktree_folder: folder.into(), ..session(RowState::Ready, "") })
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
