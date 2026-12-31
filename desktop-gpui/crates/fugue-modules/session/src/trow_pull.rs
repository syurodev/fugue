//! The transcript's row about a pull request (FUG-717): the host's words in the normal text colour, with the icon and
//! the number in the colour of the request's present state, from the sidebar's table. A request the host told nothing
//! of has the icon and colour of an unknown state and claims none. The state is also in words, in the tooltip and the accessible name.

use std::ops::Range;

use fugue_store::{PullRequest, PullState, TranscriptCodeChangeRow};
use gpui::prelude::*;
use gpui::{accesskit::Role, div, AnyElement, App, ElementId, FontWeight, HighlightStyle, Hsla, SharedString, StyledText};
use gpui_component::h_flex;
use gpui_component::tooltip::Tooltip;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{lucide, pressable, px, Tokens, ICON_SM, LINE_QUIET, TEXT_SM};

use crate::pull_face;
use crate::trow::Ctx;

/// Everything the row decides, apart from drawing it.
struct Face {
    id: ElementId,
    icon: Lucide,
    tint: Hsla,
    /// Where the words show the number, in the state's colour; only for a request the host told of.
    number: Option<Range<usize>>,
    /// The link a press opens: only an address that may be opened. It is checked again at the press.
    opens: Option<String>,
    /// Whether the mark of a link shows.
    leads: bool,
    /// `None` when there is nothing beyond the row's words.
    tooltip: Option<String>,
    /// The accessible name.
    name: String,
}

/// What the row says an open does: GitHub is named only for its own links.
fn opens_on(link: &str) -> &'static str {
    let github = url::Url::parse(link).is_ok_and(|url| url.host_str() == Some("github.com"));
    if github {
        "Opens on GitHub"
    } else {
        "Opens in the browser"
    }
}

fn face(item_id: &str, c: &TranscriptCodeChangeRow, pull: Option<&PullRequest>, t: &Tokens) -> Face {
    let openable = fugue_docview::is_public_https(&c.link);
    let (icon, tint) = pull_face::look(pull.map_or(PullState::Unknown, |pull| pull.state), t);
    let state = pull.map(|pull| format!("State: {}", pull_face::word(pull.state).to_lowercase()));
    let action = openable.then(|| opens_on(&c.link));
    let said: Vec<&str> = [state.as_deref(), action].into_iter().flatten().collect();
    let tooltip = (!said.is_empty()).then(|| said.join(". "));
    let name = tooltip.as_ref().map_or_else(|| c.text.clone(), |said| format!("{}. {said}", c.text));
    Face {
        // By the row's own id: two rows can have one link, and a row can have none.
        id: ElementId::from(SharedString::from(format!("code-change:{item_id}"))),
        icon,
        tint,
        number: pull.and_then(|pull| number_in(&c.text, pull.number)),
        opens: openable.then(|| c.link.clone()),
        // The host's label still decides it.
        leads: openable && !c.open_label.is_empty(),
        tooltip,
        name,
    }
}

/// Where the words show the request's number.
fn number_in(text: &str, number: u32) -> Option<Range<usize>> {
    let shown = format!("#{number}");
    let at = text.rfind(&shown)?;
    let end = at + shown.len();
    let more = text.get(end..).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    (!more).then_some(at..end)
}

pub(crate) fn line(item_id: &str, c: &TranscriptCodeChangeRow, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let face = face(item_id, c, ctx.model.pull_at(&c.link), t);
    let marks = face.number.map(|range| (range, HighlightStyle { color: Some(face.tint), ..Default::default() }));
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
                .child(lucide(face.icon, ICON_SM, cx).text_color(face.tint)),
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
        .when(face.leads, |el| el.child(lucide(Lucide::ExternalLink, ICON_SM, cx).text_color(t.fg_muted)));
    let tip = face.tooltip.map(SharedString::from);
    let outer = div()
        .id(face.id)
        .w_full()
        .role(if face.opens.is_some() { Role::Button } else { Role::Label })
        .aria_label(SharedString::from(face.name))
        .when_some(tip, |el, tip| el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
        .child(row);
    match face.opens {
        Some(link) => pressable(outer, ctx.open_public(link), cx).into_any_element(),
        None => outer.into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "https://github.com/o/r/pull/7";

    fn row(link: &str, open_label: &str) -> TranscriptCodeChangeRow {
        TranscriptCodeChangeRow { text: "Opened pull request o/r #7".into(), link: link.into(), open_label: open_label.into() }
    }

    fn merged() -> PullRequest {
        PullRequest { repo: "o/r".into(), number: 7, state: PullState::Merged, ..Default::default() }
    }

    #[gpui::test]
    fn the_row_takes_the_states_look_and_says_it_in_words(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
            let t = Tokens::of(cx);
            let known = face("a", &row(LINK, "Open"), Some(&merged()), t);
            assert!((known.icon, known.tint) == pull_face::look(PullState::Merged, t));
            assert_eq!(known.number, Some(24..26));
            assert_eq!(known.tooltip.as_deref(), Some("State: merged. Opens on GitHub"));
            assert_eq!(known.name, "Opened pull request o/r #7. State: merged. Opens on GitHub");
            assert_eq!(known.opens.as_deref(), Some(LINK));
            assert!(known.leads);
            let untold = face("a", &row(LINK, ""), None, t);
            assert!((untold.icon, untold.tint) == pull_face::look(PullState::Unknown, t));
            assert!(untold.icon != pull_face::look(PullState::Open, t).0, "not by colour alone");
            assert!(untold.number.is_none() && !untold.leads);
            assert_eq!(untold.tooltip.as_deref(), Some("Opens on GitHub"));
            let elsewhere = face("a", &row("https://gitlab.com/o/r/-/merge_requests/7", "Open"), None, t);
            assert_eq!(elsewhere.tooltip.as_deref(), Some("Opens in the browser"));
            let not_https = face("a", &row("http://github.com/o/r/pull/7", "Open"), None, t);
            assert!(not_https.opens.is_none() && !not_https.leads && not_https.tooltip.is_none());
            assert_eq!(not_https.name, "Opened pull request o/r #7");
            let second = face("b", &row(LINK, "Open"), None, t);
            assert!(untold.id != second.id, "two rows of one link");
        });
    }

    #[test]
    fn only_the_requests_own_number_is_marked() {
        assert_eq!(number_in("o/r #7", 7), Some(4..6));
        assert_eq!(number_in("o/r #71", 7), None);
        assert_eq!(number_in("Published", 7), None);
    }
}
