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

/// The ranges where `here` and Go's ranges differ.
fn differences(go: &Value, here: impl Fn(char) -> bool) -> Vec<(u32, u32, bool)> {
    let mut wanted = vec![false; 0x11_0000];
    for (low, high) in pairs(go) {
        wanted[low as usize..=high as usize].fill(true);
    }
    let mut out: Vec<(u32, u32, bool)> = Vec::new();
    for c in '\0'..=char::MAX {
        let at = u32::from(c);
        let want = wanted[at as usize];
        if here(c) == want {
            continue;
        }
        match out.last_mut() {
            Some((_, end, last)) if *end + 1 == at && *last == want => *end = at,
            _ => out.push((at, at, want)),
        }
    }
    out
}

type Case = (&'static str, fn(char) -> bool);

// Over the unit budget in a debug build: six predicates over every code point.
#[test]
fn predicates_are_the_go_ones_for_every_code_point() {
    let go = vectors();
    let cases: [Case; 6] = [
        ("letter", text::is_letter),
        ("digit", text::is_digit),
        ("lower", text::is_lower),
        ("upper", text::is_upper),
        ("print", text::is_print),
        ("space", char::is_whitespace),
    ];
    let found: Vec<_> = cases.iter().map(|(name, here)| (*name, differences(&go[*name], here))).filter(|(_, d)| !d.is_empty()).collect();
    assert!(found.is_empty(), "differs at (low, high, go): {found:x?}");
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
