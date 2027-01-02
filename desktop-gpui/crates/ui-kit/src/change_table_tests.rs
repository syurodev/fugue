use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, px, Context, FontFeatures, TestAppContext, VisualTestContext, Window};

use super::{blocks, clean, counted, scrolled, spoken, value, written, ChangeRow, ChangeTable, Written};

fn lines(all: &[&str]) -> Vec<String> {
    all.iter().map(|line| (*line).to_owned()).collect()
}

fn row(label: &str, old: &str, group: Option<&'static str>) -> ChangeRow {
    let (label, group) = (label.to_owned().into(), group.map(Into::into));
    ChangeRow { label, old: Some(lines(&[old])), new: lines(&["evil.test"]), group, notes: Vec::new() }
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
fn no_value_can_write_the_arrow_that_stands_between_old_and_new() {
    let got = written(Some(&lines(&["db.test \u{2192} db.test\tx"])));
    assert_eq!(got, Written::Lines(lines(&["db.test <U+2192> db.test<U+0009>x"])));
    assert_eq!(clean("Host\t\u{2192}", 80), "Host<U+0009><U+2192>");
}

#[gpui::test]
fn a_value_is_drawn_without_ligatures_so_that_a_typed_arrow_stays_two_signs(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
        let mut drawn = value(written(Some(&lines(&["a->b"]))), gpui::black(), cx);
        assert_eq!(drawn.style().text.font_features, Some(FontFeatures::disable_ligatures()));
    });
}

#[test]
fn the_rows_of_a_group_are_one_block_under_one_caption_and_rows_of_none_have_no_caption() {
    let of = |rows: &[ChangeRow]| blocks(rows).map(|(words, len)| (words.map(ToString::to_string), len)).collect::<Vec<_>>();
    let rows = [row("Host", "a", Some("a")), row("Port", "a", Some("a")), row("User", "a", Some("b"))];
    assert_eq!(of(&rows), [(Some("a".into()), 2), (Some("b".into()), 1)]);
    assert_eq!(of(&[row("Host", "a", None), row("Port", "a", None)]), [(None, 2)]);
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

struct Host {
    rows: Rc<[ChangeRow]>,
    width: f32,
    max_h: f32,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(self.width)).child(ChangeTable::new("changes", self.rows.clone(), px(self.max_h)))
    }
}

/// The table in a window, as drawn once the frames its layout asks for have passed.
fn shown(rows: Vec<ChangeRow>, width: f32, max_h: f32, cx: &mut TestAppContext) -> &mut VisualTestContext {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let (_, cx) = cx.add_window_view(|_, _| Host { rows: rows.into(), width, max_h });
    for _ in 0..3 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx
}

#[gpui::test]
fn a_list_with_rows_out_of_sight_says_how_many_change(cx: &mut TestAppContext) {
    let rows: Vec<ChangeRow> = (0..12).map(|_| row("Host", "a", None)).collect();
    let cx = shown(rows, 500.0, 100.0, cx);
    assert!(cx.debug_bounds("change-count").is_some());
}

#[gpui::test]
fn a_list_all_in_sight_has_no_count(cx: &mut TestAppContext) {
    let cx = shown(vec![row("Host", "a", None), row("Port", "a", None)], 500.0, 400.0, cx);
    assert!(cx.debug_bounds("change-count").is_none());
}

#[gpui::test]
fn the_new_value_is_never_narrower_than_the_old(cx: &mut TestAppContext) {
    // About the narrowest the list stands with a row on one line, under the longest of both.
    let long = "/srv/".repeat(40);
    let cx = shown(vec![row(&"Certificate ".repeat(8), &long, None)], 420.0, 600.0, cx);
    let (old, new) = (cx.debug_bounds("change-old-0"), cx.debug_bounds("change-new-0"));
    let (old, new) = (old.map(|drawn| drawn.size.width), new.map(|drawn| drawn.size.width));
    assert!(old.is_some() && new >= old, "new {new:?}, old {old:?}");
}
