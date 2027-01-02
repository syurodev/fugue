//! A table of old and new values (FUG-515): how many fields change, then one row a field, its label, what is saved and
//! what would take its place. A row that matters more than the others says why in words, on a tint. Every string it is
//! given is written as `one_line` writes it, a value in the monospaced face and a word of the app's own in the text
//! face, so that a value that reads like a message of the app does not look like one. The rows scroll inside `max_h`;
//! the area is a tab stop and the arrow, page, Home and End keys scroll it. It takes no focus by itself.
//!
//! Owner: the Kit layer. Callers: `fugue-app`.

use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{div, point, App, Div, ElementId, FontWeight, Pixels, ScrollHandle, SharedString, Stateful, Window};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};

use crate::one_line::one_line;
use crate::px;
use crate::scroll::scrollbar_for;
use crate::theme::{Tokens, GAP_TIGHT, RADIUS_SM, TEXT_CAPTION, TEXT_SM};

/// The most characters a line of a value takes.
const VALUE_MAX: usize = 300;
/// The most a label takes.
const LABEL_MAX: usize = 80;
/// In the place of an old value that nothing here knows.
const UNKNOWN: &str = "not known";
/// In the place of a value with nothing in it.
const EMPTY: &str = "empty";
/// The shares of the width of the label, the old value and the new one.
const SHARES: [f32; 3] = [0.28, 0.36, 0.36];
/// The width of "Old" and "New" where a row is stacked.
const SIDE_W: f32 = 28.0;
/// How far an arrow key scrolls.
const LINE_STEP: f32 = 24.0;

/// One field's change.
#[derive(Clone, PartialEq)]
pub struct ChangeRow {
    pub label: SharedString,
    /// The lines of the saved value; `None` where it is not known.
    pub old: Option<Vec<String>>,
    /// The lines of the value that would take its place.
    pub new: Vec<String>,
    /// Why the row stands out, each in words.
    pub emphasis: Vec<SharedString>,
}

/// A value as it is written: its lines, or a word of the app where there is none.
#[derive(Debug, PartialEq, Eq)]
enum Written {
    Word(&'static str),
    Lines(Vec<String>),
}

fn written(value: Option<&[String]>) -> Written {
    let Some(lines) = value else { return Written::Word(UNKNOWN) };
    if lines.iter().all(String::is_empty) {
        return Written::Word(EMPTY);
    }
    Written::Lines(lines.iter().map(|line| clean(line, VALUE_MAX)).collect())
}

fn clean(text: &str, max: usize) -> String {
    let (written, cut) = one_line(text, max);
    if cut {
        format!("{written}\u{2026} (cut)")
    } else {
        written.into_owned()
    }
}

/// What a screen reader says for a row.
fn spoken(label: &str, old: &Written, new: &Written, emphasis: &[SharedString]) -> String {
    let said = |value: &Written| match value {
        Written::Word(word) => (*word).to_owned(),
        Written::Lines(lines) => lines.join(", "),
    };
    let why: String = emphasis.iter().map(|why| format!(". {why}")).collect();
    format!("{label}: old {}, new {}{why}", said(old), said(new))
}

fn value(value: Written, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let column = v_flex().w_full().min_w_0().overflow_hidden().text_size(px(TEXT_SM));
    match value {
        Written::Word(word) => column.italic().text_color(t.fg_muted).child(word),
        Written::Lines(lines) => {
            let mono = cx.theme().mono_font_family.clone();
            column.font_family(mono).text_color(t.fg).children(lines.into_iter().map(|line| div().w_full().min_w_0().child(line)))
        }
    }
}

/// Why a row stands out, across the whole row so that the words are not squeezed into the label's column.
fn why(words: &SharedString, cx: &App) -> Div {
    let colour = Tokens::of(cx).tone_warning.fg;
    div().w_full().min_w_0().text_size(px(TEXT_CAPTION)).text_color(colour).child(words.clone())
}

fn row(at: usize, change: &ChangeRow, stacked: bool, cx: &App) -> Stateful<Div> {
    let t = Tokens::of(cx);
    let label = clean(&change.label, LABEL_MAX);
    let old = written(change.old.as_deref());
    let new = written(Some(&change.new));
    let said = spoken(&label, &old, &new, &change.emphasis);
    let name = div().min_w_0().text_size(px(TEXT_SM)).font_weight(FontWeight::MEDIUM).text_color(t.fg).child(label);
    let (old, new) = (value(old, cx), value(new, cx));
    let cells = if stacked {
        let side = |word: &'static str, value: Div| {
            let word = div().w(px(SIDE_W)).flex_shrink_0().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(word);
            h_flex().w_full().min_w_0().gap_2().items_start().child(word).child(value.flex_1())
        };
        v_flex().w_full().min_w_0().gap(px(GAP_TIGHT)).child(name).child(side("Old", old)).child(side("New", new))
    } else {
        columns([name, old, new])
    };
    let tint = (!change.emphasis.is_empty()).then_some(t.tone_warning.bg);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(px(GAP_TIGHT))
        .child(cells)
        .children(change.emphasis.iter().map(|words| why(words, cx)))
        .id(("change", at))
        .role(Role::ListItem)
        .aria_label(said)
        .debug_selector(move || format!("change-{at}"))
        .px_2()
        .py_1()
        .border_t_1()
        .border_color(t.border_subtle)
        .when_some(tint, |el, tint| el.bg(tint).rounded(px(RADIUS_SM)))
}

fn columns(cells: [Div; 3]) -> Div {
    let cells = cells.into_iter().zip(SHARES).map(|(cell, share)| div().flex_basis(gpui::relative(share)).min_w_0().child(cell));
    h_flex().w_full().min_w_0().gap_2().items_start().children(cells)
}

/// What stands above the rows: how many fields change, and how many of them are below.
fn counted(total: usize, shown: usize) -> String {
    match total {
        1 => "1 change".to_owned(),
        _ if total > shown => format!("{total} changes, the first {shown} shown"),
        _ => format!("{total} changes"),
    }
}

/// Where a key takes the scroll, from `at` (0 at the top, down is negative) in an area `page` high that can go `end`
/// further than its top. `None` for a key that does not scroll.
fn scrolled(key: &str, at: f32, page: f32, line: f32, end: f32) -> Option<f32> {
    let to = match key {
        "up" => at + line,
        "down" => at - line,
        "pageup" => at + page * 0.9,
        "pagedown" => at - page * 0.9,
        "home" => 0.0,
        "end" => -end,
        _ => return None,
    };
    Some(to.clamp(-end, 0.0))
}

/// The table of the changes, three columns wide or, `stacked`, one under the other for a narrow place.
#[derive(IntoElement)]
pub struct ChangeTable {
    id: ElementId,
    rows: Rc<[ChangeRow]>,
    total: usize,
    stacked: bool,
    max_h: Pixels,
    live: bool,
}

impl ChangeTable {
    /// `id` must be unique among the tables drawn together: the scroll position is kept under it.
    pub fn new(id: impl Into<ElementId>, rows: Rc<[ChangeRow]>, max_h: Pixels) -> Self {
        let total = rows.len();
        Self { id: id.into(), rows, total, stacked: false, max_h, live: true }
    }

    /// How many fields change, where that is more than the rows given.
    pub fn total(mut self, total: usize) -> Self {
        self.total = total.max(self.rows.len());
        self
    }

    pub fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    /// With `live` false it takes no key and no focus: for a table that is leaving.
    pub fn live(mut self, live: bool) -> Self {
        self.live = live;
        self
    }
}

impl RenderOnce for ChangeTable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = ElementId::from((self.id.clone(), "scroll"));
        let handle = window.use_keyed_state(key, cx, |_, _| ScrollHandle::new()).read(cx).clone();
        let t = Tokens::of(cx);
        let (muted, surface, ring) = (t.fg_muted, t.surface_base, t.row_cursor());
        let words = counted(self.total, self.rows.len());
        let count = div().px_2().pt_1().text_size(px(TEXT_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(muted).child(words.clone());
        let stacked = self.stacked;
        let head = (!stacked).then(|| {
            let word = |word: &'static str| div().text_size(px(TEXT_CAPTION)).text_color(muted).child(word);
            columns([word("Field"), word("Old"), word("New")]).px_2().py_1()
        });
        let rows: Vec<Stateful<Div>> = self.rows.iter().enumerate().map(|(at, change)| row(at, change, stacked, cx)).collect();
        let (keys, page) = (handle.clone(), f32::from(self.max_h));
        let line = f32::from(px(LINE_STEP));
        let scroller = div()
            .id((self.id.clone(), "rows"))
            .w_full()
            .max_h(self.max_h)
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&handle)
            .debug_selector(|| "change-rows".into())
            .children(rows.into_iter().map(|row| row.flex_shrink_0()));
        // The ring and the keys are on a box around the scroll: a border on the area that scrolls would keep its last
        // pixels out of reach.
        let area = div()
            .id(self.id)
            .role(Role::List)
            .aria_label(words)
            .focusable()
            .tab_stop(self.live)
            .w_full()
            .rounded(px(RADIUS_SM))
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(|s| s.border_color(ring))
            .when(self.live, |el| {
                el.on_key_down(move |event, window, cx| {
                    let at = keys.offset();
                    let end = f32::from(keys.max_offset().y);
                    if let Some(y) = scrolled(&event.keystroke.key, f32::from(at.y), page, line, end) {
                        keys.set_offset(point(at.x, gpui::px(y)));
                        cx.stop_propagation();
                        window.refresh();
                    }
                })
            })
            .child(scrollbar_for(scroller, &handle));
        v_flex()
            .w_full()
            .min_w_0()
            // On a surface of its own, so that the rows read the same in a banner of any tone.
            .p_1()
            .bg(surface)
            .rounded(px(RADIUS_SM))
            .debug_selector(|| "change-table".into())
            .child(count)
            .children(head)
            .child(area)
    }
}

#[cfg(test)]
mod tests {
    use super::{clean, counted, scrolled, spoken, written, Written};

    fn lines(all: &[&str]) -> Vec<String> {
        all.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn a_value_that_is_not_there_is_said_in_words_and_never_left_blank() {
        assert_eq!(written(None), Written::Word("not known"));
        assert_eq!(written(Some(&[])), Written::Word("empty"));
        assert_eq!(written(Some(&lines(&[""]))), Written::Word("empty"));
        // A value that reads like the word stays a value.
        assert_eq!(written(Some(&lines(&["not known"]))), Written::Lines(lines(&["not known"])));
    }

    #[test]
    fn a_hostile_value_is_one_line_and_cut_with_the_cut_shown() {
        let got = written(Some(&lines(&["a\u{202E}b\nc\u{200B}d", &"x".repeat(10_000)])));
        let Written::Lines(got) = got else { unreachable!("two lines were given") };
        assert_eq!(got[0], "a<U+202E>b\u{21B5}c<U+200B>d");
        assert_eq!(got[1], format!("{}\u{2026} (cut)", "x".repeat(300)));
        assert_eq!(clean("Host\u{2067}", 80), "Host<U+2067>");
        let said = spoken("Host", &Written::Word("empty"), &Written::Lines(lines(&["evil.test"])), &["Trust anchor changed".into()]);
        assert_eq!(said, "Host: old empty, new evil.test. Trust anchor changed");
    }

    #[test]
    fn the_count_says_how_many_change_and_how_many_are_shown() {
        assert_eq!(counted(1, 1), "1 change");
        assert_eq!(counted(3, 3), "3 changes");
        assert_eq!(counted(80, 64), "80 changes, the first 64 shown");
    }

    #[test]
    fn keys_scroll_within_the_rows_and_others_are_left_alone() {
        let to = |key, at| scrolled(key, at, 100.0, 24.0, 300.0);
        assert_eq!((to("down", 0.0), to("up", 0.0), to("pagedown", 0.0)), (Some(-24.0), Some(0.0), Some(-90.0)));
        assert_eq!((to("end", 0.0), to("home", -200.0), to("down", -290.0)), (Some(-300.0), Some(0.0), Some(-300.0)));
        assert_eq!(to("a", 0.0), None);
    }
}
