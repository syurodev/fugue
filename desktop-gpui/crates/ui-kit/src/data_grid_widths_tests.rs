//! Which values are shaped, and what the others are taken to be.

use super::*;

/// A value of only narrow characters the font lacks, `em` ems of them at one em each.
fn guess(em: f32) -> Guess {
    Guess { text: em.to_string(), style: Style::Plain, known: 0.0, wide: 0.0, other: em, marks: 1.0 }
}

fn guesses(ems: &[f32]) -> Vec<Guess> {
    ems.iter().copied().map(guess).collect()
}

/// `settle` of the first column of a measure.
fn first(widest: f32, guessed: Vec<Guess>, cap: f32, shape: impl FnMut(&Guess) -> f32) -> f32 {
    settle(widest, guessed, cap, &mut 0, shape)
}

#[test]
fn only_the_widest_guesses_are_shaped_and_the_rest_follow_them() {
    let mut shaped = Vec::new();
    // Each is half as wide as guessed, but the widest one.
    let widest = first(5.0, guesses(&[10.0, 50.0, 30.0, 40.0, 20.0]), 1_000.0, |g| {
        shaped.push(g.other);
        g.other * if g.other == 50.0 { 0.2 } else { 0.5 }
    });
    assert_eq!(shaped, [50.0, 40.0, 30.0]);
    assert_eq!(widest, 21.0, "the widest shaped one, with its mark");
    // Of one not shaped, what is known stays, and the rest falls short as the shaped ones did at most.
    let mut guessed = guesses(&[100.0, 99.0, 98.0]);
    guessed.push(Guess { known: 60.0, ..guess(30.0) });
    let widest = first(5.0, guessed, 1_000.0, |g| g.other * if g.other == 98.0 { 0.5 } else { 0.25 });
    assert_eq!(widest, 60.0 + 30.0 * 0.5 + 1.0);
}

#[test]
fn equal_values_are_shaped_once() {
    let mut shaped = Vec::new();
    first(0.0, guesses(&[50.0, 20.0, 50.0, 30.0, 50.0, 20.0, 10.0]), 1_000.0, |g| {
        shaped.push(g.other);
        g.other
    });
    assert_eq!(shaped, [50.0, 30.0, 20.0]);
}

#[test]
fn a_wide_character_is_not_measured_by_what_narrow_ones_taught() {
    let emoji = Guess { text: "emoji".into(), style: Style::Plain, known: 50.0, wide: 16.0, other: 0.0, marks: 0.0 };
    let mut guessed = guesses(&[150.0, 140.0, 130.0]);
    guessed.push(emoji);
    // Not among the three shaped, and wider than any of them.
    let widest = first(0.0, guessed, 1_000.0, |g| g.other * 0.4);
    assert_eq!(widest, 66.0);
    // A value with both teaches nothing: its wide part is only about known.
    let mixed = |em: f32| Guess { text: em.to_string(), style: Style::Plain, known: 0.0, wide: em, other: em, marks: 0.0 };
    let widest = first(0.0, vec![mixed(40.0), mixed(30.0), mixed(20.0), guess(30.0)], 1_000.0, |g| g.wide);
    assert_eq!(widest, 40.0f32.max(30.0 + 1.0));
}

#[test]
fn nothing_is_shaped_once_the_column_is_past_its_cap() {
    let mut shaped = 0;
    let count = |_: &Guess| {
        shaped += 1;
        500.0
    };
    assert_eq!(first(5.0, guesses(&[50.0, 40.0]), 360.0, count), 501.0);
    assert_eq!(shaped, 1);
    assert_eq!(first(400.0, guesses(&[50.0]), 360.0, |_| unreachable!("past the cap already")), 400.0);
}

#[test]
fn many_columns_of_distinct_values_shape_one_each_after_the_first_twenty() {
    let (mut spent, mut shaped) = (0, 0);
    for col in 0..100 {
        let values =
            (0..50).map(|row| Guess { text: format!("{col}:{row}"), style: Style::Plain, known: 0.0, wide: 336.0, other: 0.0, marks: 0.0 });
        let widest = settle(0.0, values.collect(), 360.0, &mut spent, |g| {
            shaped += 1;
            g.wide
        });
        assert_eq!(widest, 336.0);
    }
    assert_eq!((shaped, spent), (20 * SHAPED_MAX + 80, 20 * SHAPED_MAX + 80));
}

#[test]
fn the_parts_of_a_joined_emoji_count_as_one() {
    let family = ['\u{1F468}', '\u{200D}', '\u{1F469}', '\u{FE0F}', '\u{200D}', '\u{1F467}', '\u{1F3FD}'];
    let mut joined = false;
    let widths = family.map(|c| lacked(c, std::mem::replace(&mut joined, c == '\u{200D}')));
    assert_eq!(widths.iter().filter(|w| **w != Lacked::Nothing).collect::<Vec<_>>(), [&Lacked::Wide(1.3)]);
    // A joiner also joins letters, which keep their width.
    assert_eq!(lacked('\u{915}', true), Lacked::Other);
    assert_eq!((lacked('\u{6F22}', false), lacked('\u{1F1FB}', false)), (Lacked::Wide(1.0), Lacked::Wide(0.65)));
}
