//! Every code point, against what Go's `unicode` and `strconv` say.

use serde_json::Value;

use crate::text;

fn vectors() -> Value {
    serde_json::from_str(include_str!("../../testdata/unicode.json")).unwrap_or_else(|err| panic!("unicode.json: {err}"))
}

fn pairs(value: &Value) -> impl Iterator<Item = (u32, u32)> + '_ {
    let number = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or_default();
    value.as_array().into_iter().flatten().map(move |pair| (number(&pair[0]), number(&pair[1])))
}

type Range = (u32, u32);

/// The runs of code points of one general category, which is all the predicates of `text` look
/// at, so each run is asked about at its two ends and not at every code point.
fn runs() -> Vec<(char, char)> {
    let mut runs: Vec<(char, char, _)> = Vec::new();
    for c in '\0'..=char::MAX {
        let category = text::category(c);
        match runs.last_mut() {
            Some((_, end, last)) if u32::from(*end) + 1 == u32::from(c) && *last == category => *end = c,
            _ => runs.push((c, c, category)),
        }
    }
    runs.into_iter().map(|(low, high, _)| (low, high)).collect()
}

/// Ranges with no two that touch.
fn merged(ranges: impl Iterator<Item = Range>) -> Vec<Range> {
    let mut out: Vec<Range> = Vec::new();
    for (low, high) in ranges {
        match out.last_mut() {
            Some((_, end)) if *end + 1 >= low => *end = high.max(*end),
            _ => out.push((low, high)),
        }
    }
    out
}

type Case = (&'static str, fn(char) -> bool);

#[test]
fn predicates_are_the_go_ones_for_every_code_point() {
    let go = vectors();
    let cases: [Case; 5] = [
        ("letter", text::is_letter),
        ("digit", text::is_digit),
        ("lower", text::is_lower),
        ("upper", text::is_upper),
        ("print", text::is_print),
    ];
    let runs = runs();
    for (name, here) in cases {
        let found = runs.iter().filter(|(low, high)| {
            assert_eq!(here(*low), here(*high), "{name}: differs inside one category at {low:?}..{high:?}");
            here(*low)
        });
        // The surrogates are no `char`: Go has them in no range of these.
        let found = merged(found.map(|&(low, high)| (u32::from(low), u32::from(high))));
        assert_eq!(found, merged(pairs(&go[name])), "{name}: (low, high) here and in Go");
    }
    // `space` is the standard library's, which is cheap to ask everywhere.
    let spaces = ('\0'..=char::MAX).filter(|c| c.is_whitespace()).map(|c| (u32::from(c), u32::from(c)));
    assert_eq!(merged(spaces), merged(pairs(&go["space"])), "space");
}

#[test]
fn lowercase_is_the_go_one_for_every_code_point() {
    let go: std::collections::HashMap<u32, u32> = pairs(&vectors()["to"]).collect();
    let found: Vec<(u32, u32)> = ('\0'..=char::MAX)
        .map(|c| (u32::from(c), u32::from(text::lower_char(c))))
        .filter(|(from, to)| go.get(from).copied().unwrap_or(*from) != *to)
        .collect();
    assert!(found.is_empty(), "lowercase differs: {found:x?}");
}
