//! A list of old and new values (FUG-515): one line a field, its label, what is saved, an arrow and what would take its
//! place, in columns as wide as their longest entry. The rows of one group are one block (`grouped_rows.rs`) under its
//! caption, said once. The list has no fill of its own, so that it lies on the surface it is put on (FUG-732). Every
//! string it is given
//! is written as `one_line` writes it, a value in the monospaced face and a word of the app's own in the text face, so
//! that a value that reads like a message of the app does not look like one. The rows scroll inside `max_h`; the area is
//! a tab stop and the arrow, page, Home and End keys scroll it. It takes no focus by itself.
//!
//! Owner: the Kit layer. Callers: `fugue-app`.

use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{div, point, relative, App, Div, ElementId, FontWeight, Hsla, Pixels, ScrollHandle, SharedString, Stateful, Window};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use crate::grouped_rows::grouped_rows;
use crate::measure::{small_mono_advance, small_text_width};
use crate::one_line::one_line;
use crate::px;
use crate::scroll::scrollbar_for;
use crate::theme::{Tokens, GAP_TIGHT, RADIUS_CARD, TEXT_CAPTION, TEXT_SM};
use crate::widgets::{lucide, ICON_SM};

/// The most characters a line of a value takes.
const VALUE_MAX: usize = 300;
/// The most a label takes.
const LABEL_MAX: usize = 80;
/// In the place of an old value that nothing here knows.
const UNKNOWN: &str = "not known";
/// In the place of a value with nothing in it.
const EMPTY: &str = "empty";
/// The most of the width that the labels and the old values take; the new values have the rest.
const LABEL_SHARE: f32 = 0.3;
const OLD_SHARE: f32 = 0.36;
/// Above and under the lines of a row, and at its sides. The scrollbar lies over the room at the trailing side.
const ROW_PAD_Y: f32 = 6.0;
const ROW_PAD_X: f32 = 12.0;
/// A line of a row, which the arrow is centred on.
const LINE: f32 = 18.0;
/// The space between the columns.
const COLUMN_GAP: f32 = 12.0;
/// From one block to the caption of the next. What stands over the list keeps the same between its words and the first
/// caption.
pub const CHANGE_GROUP_SPACE: f32 = 12.0;
/// How much wider the list's own box is than its blocks, before and after them: the ring of the list stands in that
/// room, and after the blocks the scrollbar too, so that it lies over no block. The caller puts a negative margin of
/// each on what holds the list, outside anything that clips it, so that the blocks stay in line with what is above and
/// under them.
pub const CHANGE_LIST_REACH: f32 = 4.0;
pub const CHANGE_LIST_REACH_END: f32 = 12.0;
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
    /// The caption of the row's group, said once over its rows, which stand together. `None` where there are no groups.
    pub group: Option<SharedString>,
    /// What else is to be said of the row, each in words, under it.
    pub notes: Vec<SharedString>,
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
fn spoken(label: &str, old: &Written, new: &Written, group: Option<&SharedString>, notes: &[SharedString]) -> String {
    let said = |value: &Written| match value {
        Written::Word(word) => (*word).to_owned(),
        Written::Lines(lines) => lines.join(", "),
    };
    let also: String = group.into_iter().chain(notes).map(|words| format!(". {words}")).collect();
    format!("{label}: old {}, new {}{also}", said(old), said(new))
}

/// The rows as their blocks: the rows of one group that stand together, with its caption.
fn blocks(rows: &[ChangeRow]) -> impl Iterator<Item = (Option<&SharedString>, usize)> {
    rows.chunk_by(|a, b| a.group == b.group).map(|block| (block.first().and_then(|row| row.group.as_ref()), block.len()))
}

/// A row as it is written.
struct Line {
    label: String,
    old: Written,
    new: Written,
    said: String,
}

fn line(change: &ChangeRow) -> Line {
    let label = clean(&change.label, LABEL_MAX);
    let old = written(change.old.as_deref());
    let new = written(Some(&change.new));
    let said = spoken(&label, &old, &new, change.group.as_ref(), &change.notes);
    Line { label, old, new, said }
}

/// The widths of the label and the old value columns, in design pixels: as wide as the longest of each.
fn columns(lines: &[Line], window: &Window, cx: &App) -> (f32, f32) {
    let advance = small_mono_advance(window, cx);
    let of_text = |text: &str| small_text_width(text, FontWeight::NORMAL, window, cx);
    let label = lines.iter().map(|line| of_text(&line.label)).fold(0.0, f32::max);
    let old = lines.iter().map(|line| match &line.old {
        Written::Word(word) => of_text(word),
        Written::Lines(lines) => lines.iter().map(|line| line.chars().count()).max().unwrap_or(0) as f32 * advance,
    });
    // A pixel to spare, so that the rounding of the layout wraps nothing that fits.
    (label.ceil() + 1.0, old.fold(0.0, f32::max).ceil() + 1.0)
}

fn value(value: Written, colour: Hsla, cx: &App) -> Div {
    let column = v_flex().min_w_0().max_w_full().overflow_hidden().text_color(colour);
    match value {
        Written::Word(word) => column.italic().text_color(Tokens::of(cx).fg_muted).child(word),
        Written::Lines(lines) => {
            let mono = cx.theme().mono_font_family.clone();
            column.font_family(mono).children(lines.into_iter().map(|line| div().min_w_0().child(line)))
        }
    }
}

/// One field: on one line in columns of `widths`, or, with none, its label over "old, arrow, new".
fn row(at: usize, line: Line, notes: &[SharedString], widths: Option<(f32, f32)>, cx: &App) -> Stateful<Div> {
    let t = Tokens::of(cx);
    let (fg, muted) = (t.fg, t.fg_muted);
    let name = div().min_w_0().text_color(muted).child(line.label);
    let (old, new) = (value(line.old, muted, cx), value(line.new, fg, cx));
    let arrow = h_flex().h(px(LINE)).flex_shrink_0().items_center().child(lucide(Lucide::ArrowRight, ICON_SM, cx));
    let cells = match widths {
        Some((label_w, old_w)) => {
            let name = name.w(px(label_w)).max_w(relative(LABEL_SHARE)).flex_shrink_0();
            let old = div().w(px(old_w)).max_w(relative(OLD_SHARE)).flex_shrink_0().min_w_0().child(old);
            let new = div().flex_1().min_w_0().child(new);
            h_flex().w_full().min_w_0().items_start().gap(px(COLUMN_GAP)).child(name).child(old).child(arrow).child(new)
        }
        None => {
            // The arrow goes with the new value when the two do not fit on one line.
            let after = h_flex().min_w_0().max_w_full().items_start().gap_2().child(arrow).child(new);
            let values = h_flex().w_full().min_w_0().flex_wrap().items_start().gap_x_2().child(old).child(after);
            v_flex().w_full().min_w_0().child(name).child(values)
        }
    };
    let note = |words: &SharedString| div().w_full().min_w_0().text_size(px(TEXT_CAPTION)).text_color(fg).child(words.clone());
    v_flex()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .py(px(ROW_PAD_Y))
        .px(px(ROW_PAD_X))
        .gap(px(GAP_TIGHT))
        .text_size(px(TEXT_SM))
        .line_height(px(LINE))
        .child(cells)
        .children(notes.iter().map(note))
        .id(("change", at))
        .role(Role::ListItem)
        .aria_label(line.said)
        .debug_selector(move || format!("change-{at}"))
}

fn caption(words: &SharedString, first: bool, cx: &App) -> Div {
    let fg = Tokens::of(cx).fg;
    let words = div().text_size(px(TEXT_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(fg).child(words.clone());
    let space = px(CHANGE_GROUP_SPACE);
    div().w_full().min_w_0().flex_shrink_0().pb(px(ROW_PAD_Y)).when(!first, |el| el.pt(space)).child(words)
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

/// The list of the changes, one line a field or, `stacked`, the label over the values for a narrow place.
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
        let (muted, ring) = (t.fg_muted, t.row_cursor());
        let words = counted(self.total, self.rows.len());
        // How many there are is said on screen only where some of them are left out.
        let count = (self.total > self.rows.len()).then(|| div().pb_1().text_size(px(TEXT_CAPTION)).text_color(muted).child(words.clone()));
        let lines: Vec<Line> = self.rows.iter().map(line).collect();
        let widths = (!self.stacked).then(|| columns(&lines, window, cx));
        let mut rows =
            lines.into_iter().zip(self.rows.iter()).enumerate().map(|(at, (line, change))| row(at, line, &change.notes, widths, cx));
        let mut parts = Vec::new();
        for (at, (words, len)) in blocks(&self.rows).enumerate() {
            parts.extend(words.map(|words| caption(words, at == 0, cx).into_any_element()));
            let block: Vec<Stateful<Div>> = rows.by_ref().take(len).collect();
            parts.push(div().w_full().flex_shrink_0().child(grouped_rows(("change-block", at), block, cx)).into_any_element());
        }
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
            // The ring's border takes the first pixel of the room around the blocks.
            .pl(px(CHANGE_LIST_REACH - 1.0))
            .pr(px(CHANGE_LIST_REACH_END - 1.0))
            .py(px(CHANGE_LIST_REACH - 1.0))
            .debug_selector(|| "change-rows".into())
            .children(parts);
        // The ring and the keys are on a box around the scroll: a border on the area that scrolls would keep its last
        // pixels out of reach.
        let area = div()
            .id(self.id)
            .role(Role::List)
            .aria_label(words)
            .focusable()
            .tab_stop(self.live)
            // Concentric with the blocks inside it.
            .rounded(px(RADIUS_CARD))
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
        v_flex().w_full().min_w_0().debug_selector(|| "change-table".into()).children(count).child(area)
    }
}

#[cfg(test)]
mod tests {
    use super::{blocks, clean, counted, scrolled, spoken, written, ChangeRow, Written};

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
        let (group, notes) = ("What is trusted".into(), ["Contains a letter".into()]);
        let said = spoken("Host", &Written::Word("empty"), &Written::Lines(lines(&["evil.test"])), Some(&group), &notes);
        assert_eq!(said, "Host: old empty, new evil.test. What is trusted. Contains a letter");
    }

    #[test]
    fn the_rows_of_a_group_are_one_block_under_one_caption_and_rows_of_none_have_no_caption() {
        let row = |group: Option<&'static str>| {
            let (label, group) = ("Host".into(), group.map(Into::into));
            ChangeRow { label, old: None, new: Vec::new(), group, notes: Vec::new() }
        };
        let of = |rows: &[ChangeRow]| blocks(rows).map(|(words, len)| (words.map(ToString::to_string), len)).collect::<Vec<_>>();
        let rows = [row(Some("a")), row(Some("a")), row(Some("b"))];
        assert_eq!(of(&rows), [(Some("a".into()), 2), (Some("b".into()), 1)]);
        assert_eq!(of(&[row(None), row(None)]), [(None, 2)]);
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
