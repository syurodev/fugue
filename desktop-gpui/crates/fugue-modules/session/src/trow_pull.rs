//! The transcript's row about a pull request (FUG-717): the host's words in the normal text colour, with the icon and
//! the number in the colour of the request's present state, from the sidebar's table. A request the host told nothing
//! of has a neutral icon and claims no state. The state is also in words, in the tooltip and the accessible name.

use fugue_store::{PullState, TranscriptCodeChangeRow};
use gpui::prelude::*;
use gpui::{accesskit::Role, div, AnyElement, App, ElementId, FontWeight, HighlightStyle, SharedString, StyledText};
use gpui_component::h_flex;
use gpui_component::tooltip::Tooltip;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{lucide, pressable, px, Tokens, ICON_SM, LINE_QUIET, TEXT_SM};

use crate::pull_face;
use crate::trow::Ctx;

const OPEN: &str = "Open on GitHub";

/// What the row says of itself.
#[derive(Debug, PartialEq, Eq)]
struct Said {
    /// The tooltip; `None` when there is nothing beyond the row's words.
    tooltip: Option<String>,
    /// The accessible name.
    name: String,
}

fn said(text: &str, state: Option<PullState>, openable: bool) -> Said {
    let state = state.map(pull_face::word);
    let tooltip = match (state, openable) {
        (Some(state), true) => Some(format!("{state} \u{00b7} {OPEN}")),
        (Some(state), false) => Some(state.to_owned()),
        (None, true) => Some(OPEN.to_owned()),
        (None, false) => None,
    };
    let mut name = text.to_owned();
    if let Some(state) = state {
        name = format!("{name}, {}", state.to_lowercase());
    }
    if openable {
        name = format!("{name}. {OPEN}");
    }
    Said { tooltip, name }
}

/// Where the words show the request's number.
fn number_in(text: &str, number: u32) -> Option<std::ops::Range<usize>> {
    let shown = format!("#{number}");
    let at = text.rfind(&shown)?;
    let end = at + shown.len();
    let more = text[end..].starts_with(|c: char| c.is_ascii_digit());
    (!more).then_some(at..end)
}

/// Whether the row shows that it leads somewhere: the host's label still decides it, for a link that may be opened.
fn leads(openable: bool, open_label: &str) -> bool {
    openable && !open_label.is_empty()
}

pub(crate) fn line(c: &TranscriptCodeChangeRow, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let pull = ctx.model.pull_at(&c.link);
    let openable = fugue_docview::is_public_https(&c.link);
    let (icon, tint) = match pull {
        Some(pull) => pull_face::look(pull.state, t),
        None => (Lucide::GitPullRequest, t.fg_subtle),
    };
    let number = pull.and_then(|pull| number_in(&c.text, pull.number));
    let marks = number.map(|range| (range, HighlightStyle { color: Some(tint), ..Default::default() }));
    let said = said(&c.text, pull.map(|pull| pull.state), openable);
    let leads = leads(openable, &c.open_label);
    let row = h_flex()
        .w_full()
        .min_w_0()
        .min_h(px(LINE_QUIET))
        .px_1()
        .gap_2()
        .items_center()
        .child(
            div()
                .flex_shrink_0()
                .size(px(ICON_SM))
                .flex()
                .items_center()
                .justify_center()
                .child(lucide(icon, ICON_SM, cx).text_color(tint)),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(TEXT_SM))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.fg)
                .child(StyledText::new(SharedString::from(c.text.clone())).with_highlights(marks)),
        )
        .when(leads, |el| el.child(lucide(Lucide::ExternalLink, ICON_SM, cx).text_color(t.fg_muted)));
    let id = ElementId::from(SharedString::from(format!("code-change:{}", c.link)));
    let tip = said.tooltip.map(SharedString::from);
    let outer = div()
        .id(id)
        .w_full()
        .role(if openable { Role::Button } else { Role::Label })
        .aria_label(SharedString::from(said.name))
        .when_some(tip, |el, tip| el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
        .child(row);
    match openable {
        true => pressable(outer, ctx.open_public(c.link.clone()), cx).into_any_element(),
        false => outer.into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_is_said_in_words_and_none_is_claimed_without_one() {
        let merged = said("Opened pull request o/r #7", Some(PullState::Merged), true);
        assert_eq!(merged.tooltip.as_deref(), Some("Merged \u{00b7} Open on GitHub"));
        assert_eq!(merged.name, "Opened pull request o/r #7, merged. Open on GitHub");
        let unmatched = said("Opened pull request o/r #7", None, true);
        assert_eq!(unmatched.tooltip.as_deref(), Some("Open on GitHub"));
        assert_eq!(unmatched.name, "Opened pull request o/r #7. Open on GitHub");
        assert_eq!(said("Published", None, false), Said { tooltip: None, name: "Published".into() });
    }

    #[test]
    fn the_link_mark_shows_for_the_hosts_label_on_an_openable_link_only() {
        assert!(leads(true, "Open"));
        assert!(!leads(true, ""));
        assert!(!leads(false, "Open"));
    }

    #[test]
    fn only_the_requests_own_number_is_marked() {
        assert_eq!(number_in("o/r #7", 7), Some(4..6));
        assert_eq!(number_in("o/r #71", 7), None);
        assert_eq!(number_in("Published", 7), None);
    }
}
