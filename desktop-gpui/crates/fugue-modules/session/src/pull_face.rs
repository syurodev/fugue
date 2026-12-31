//! How a pull request reads (FUG-685): the mark at the right of a sidebar row, and an entry of the row's card. A state
//! is always said in words as well as in colour.

use fugue_store::{PullRequest, PullState};
use gpui::prelude::*;
use gpui::{accesskit::Role, div, App, FontWeight, Hsla, SharedString};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{lucide, px, Tokens, ICON_SM, TEXT_BODY, TEXT_CAPTION};

/// The word for a state.
pub(crate) fn word(state: PullState) -> &'static str {
    match state {
        PullState::Open => "Open",
        PullState::Draft => "Draft",
        PullState::Merged => "Merged",
        PullState::Closed => "Closed",
        PullState::Unknown => "State unknown",
    }
}

/// The icon and the colour of a state: the sidebar's marks, its card and the transcript's row all draw these.
pub(crate) fn look(state: PullState, t: &Tokens) -> (Lucide, Hsla) {
    match state {
        PullState::Open => (Lucide::GitPullRequest, t.status_success),
        PullState::Unknown => (Lucide::GitPullRequestArrow, t.fg_subtle),
        PullState::Draft => (Lucide::GitPullRequestDraft, t.fg_subtle),
        PullState::Merged => (Lucide::GitMerge, t.merged()),
        PullState::Closed => (Lucide::GitPullRequestClosed, t.status_danger),
    }
}

/// What the mark of a row says to a screen reader. `None` with no pull request.
pub(crate) fn mark_label(count: u32, state: PullState) -> Option<String> {
    let state = word(state).to_lowercase();
    match count {
        0 => None,
        1 => Some(format!("1 pull request, {state}")),
        n => Some(format!("{n} pull requests, {state}")),
    }
}

/// The number beside the icon; one pull request shows none.
pub(crate) fn mark_count(count: u32) -> Option<String> {
    (count > 1).then(|| count.to_string())
}

/// The mark at the right of a row.
pub(crate) fn mark(key: &str, count: u32, state: PullState, cx: &App) -> Option<gpui::AnyElement> {
    let label = mark_label(count, state)?;
    let (icon, color) = look(state, Tokens::of(cx));
    let number = mark_count(count).map(|n| div().text_size(px(TEXT_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(color).child(n));
    Some(
        h_flex()
            .id(SharedString::from(format!("pulls:{key}")))
            // Without a role the label is not in the accessibility tree.
            .role(Role::Image)
            .aria_label(SharedString::from(label))
            .flex_shrink_0()
            .items_center()
            .gap(px(2.0))
            .child(lucide(icon, ICON_SM, cx).text_color(color))
            .children(number)
            .into_any_element(),
    )
}

/// The title of an entry; the number stands for one the host has not read.
pub(crate) fn title(pull: &PullRequest) -> String {
    if pull.title.is_empty() {
        format!("Pull request #{}", pull.number)
    } else {
        pull.title.clone()
    }
}

/// The accessible name of an entry. The counts of lines are said only once `gh` has read the request.
pub(crate) fn spoken(pull: &PullRequest) -> String {
    let lines = match pull.state {
        PullState::Unknown => String::new(),
        _ => format!(", {} lines added, {} removed", pull.additions, pull.deletions),
    };
    format!("{}: {}, {} #{}{lines}. Open on GitHub", word(pull.state), title(pull), pull.repo, pull.number)
}

/// The two lines of an entry.
pub(crate) fn entry(pull: &PullRequest, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let (icon, tint) = look(pull.state, t);
    let counts = (pull.state != PullState::Unknown).then(|| {
        h_flex()
            .flex_shrink_0()
            .gap_1()
            .child(div().text_color(t.status_success).child(format!("+{}", pull.additions)))
            .child(div().text_color(t.status_danger).child(format!("\u{2212}{}", pull.deletions)))
    });
    v_flex().w_full().min_w_0().child(div().w_full().truncate().text_size(px(TEXT_BODY)).child(title(pull))).child(
        h_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .items_center()
            .text_size(px(TEXT_CAPTION))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
                    .text_color(tint)
                    .child(lucide(icon, ICON_SM, cx).text_color(tint))
                    .child(word(pull.state)),
            )
            .child(div().flex_1().min_w_0().truncate().text_color(t.fg_muted).child(format!("{} #{}", pull.repo, pull.number)))
            .children(counts),
    )
}

/// Why a card shows fewer pull requests than its row counts.
pub(crate) fn hidden(count: u32) -> String {
    match count {
        1 => "1 pull request is hidden: its repository name holds a protected value.".into(),
        n => format!("{n} pull requests are hidden: their repository names hold a protected value."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_shows_a_count_only_above_one_and_says_the_state_in_words() {
        assert_eq!(mark_label(0, PullState::Open), None);
        assert_eq!(mark_label(1, PullState::Merged).as_deref(), Some("1 pull request, merged"));
        assert_eq!(mark_label(3, PullState::Unknown).as_deref(), Some("3 pull requests, state unknown"));
        assert_eq!(mark_count(1), None);
        assert_eq!(mark_count(19).as_deref(), Some("19"));
    }

    #[test]
    fn an_entry_not_yet_read_has_its_number_and_no_line_counts() {
        let mut pull = PullRequest { repo: "o/r".into(), number: 7, ..Default::default() };
        assert_eq!(spoken(&pull), "State unknown: Pull request #7, o/r #7. Open on GitHub");
        (pull.state, pull.title, pull.additions, pull.deletions) = (PullState::Draft, "Add it".into(), 3, 1);
        assert_eq!(spoken(&pull), "Draft: Add it, o/r #7, 3 lines added, 1 removed. Open on GitHub");
    }
}
