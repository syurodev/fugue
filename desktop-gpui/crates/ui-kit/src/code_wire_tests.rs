use super::*;

const TEXT: &str = "a é\nb\n";

fn run(start: u32, end: u32, name: u16) -> Run {
    Run { start, end, name }
}

fn sent(runs: Vec<Run>, names: &[&str], folds: Vec<FoldRange>) -> Vec<u8> {
    let names = names.iter().map(|name| (*name).to_owned().into()).collect();
    answer(&Ok(Parsed { spans: Spans::of(runs, names), folds }))
}

#[test]
fn a_request_and_an_answer_come_through_as_they_went() {
    let bytes = request("rust", Duration::from_millis(1800), TEXT);
    assert_eq!(read_request(&bytes), Some(("rust", Duration::from_millis(1800), TEXT)));
    let bytes = sent(vec![run(0, 1, 0), run(2, 4, 0)], &["keyword"], vec![FoldRange::new(0, 1)]);
    let Some(Ok(read)) = read_answer(&bytes, TEXT) else { panic!("refused") };
    assert_eq!(read.spans.parts().0, [run(0, 1, 0), run(2, 4, 0)]);
    assert_eq!(read.folds, [FoldRange::new(0, 1)]);
    for plain in [Plain::TooLarge, Plain::TooSlow, Plain::Shape, Plain::Dollars] {
        assert_eq!(read_answer(&answer(&Err(plain)), TEXT).and_then(Result::err), Some(plain));
    }
}

#[test]
fn an_answer_that_cannot_be_right_is_refused() {
    let good = sent(vec![run(0, 1, 0)], &["keyword"], Vec::new());
    let mut huge = vec![0];
    huge.extend_from_slice(&0u32.to_le_bytes());
    huge.extend_from_slice(&u32::MAX.to_le_bytes());
    let cases = [
        ("no bytes", Vec::new()),
        ("an unknown status", vec![200]),
        ("more after a refusal", vec![1, 0]),
        ("cut short", good[..good.len() - 1].to_vec()),
        ("more after the end", [good.clone(), vec![0]].concat()),
        ("a count with nothing behind it", huge),
        ("past the text", sent(vec![run(0, 99, 0)], &["keyword"], Vec::new())),
        ("inside a character", sent(vec![run(0, 3, 0)], &["keyword"], Vec::new())),
        ("empty", sent(vec![run(1, 1, 0)], &["keyword"], Vec::new())),
        ("out of order", sent(vec![run(4, 5, 0), run(0, 1, 0)], &["keyword"], Vec::new())),
        ("over another", sent(vec![run(0, 2, 0), run(1, 4, 0)], &["keyword"], Vec::new())),
        ("a name not sent", sent(vec![run(0, 1, 1)], &["keyword"], Vec::new())),
        ("a name of no capture", sent(Vec::new(), &["a b"], Vec::new())),
        ("a fold past the lines", sent(Vec::new(), &[], vec![FoldRange::new(0, 9)])),
        ("two folds of a line", sent(Vec::new(), &[], vec![FoldRange::new(0, 1), FoldRange::new(0, 2)])),
    ];
    for (what, bytes) in cases {
        assert!(read_answer(&bytes, TEXT).is_none(), "{what}");
    }
    assert!(read_answer(&good, TEXT).is_some());
}

/// Also when every name it counts is there: what the app holds for one answer is bounded.
#[test]
fn an_answer_with_more_names_than_allowed_is_refused() {
    let of = |names: usize| {
        let mut bytes = vec![0];
        bytes.extend_from_slice(&(names as u32).to_le_bytes());
        // Each name empty, then no runs and no folds.
        bytes.resize(bytes.len() + names + 8, 0);
        read_answer(&bytes, "text").is_some()
    };
    assert!(of(MAX_NAMES));
    assert!(!of(MAX_NAMES + 1));
}

/// Looked at before anything is set aside for that many.
#[test]
fn a_count_of_more_than_the_answer_can_hold_is_refused() {
    let count = |count: u32, left: usize| {
        let mut bytes = count.to_le_bytes().to_vec();
        bytes.resize(4 + left, 0);
        take_count(&mut bytes.as_slice(), RUN_BYTES, usize::MAX)
    };
    assert_eq!(count(3, 3 * RUN_BYTES), Some(3));
    assert_eq!(count(3, 3 * RUN_BYTES - 1), None);
    assert_eq!(count(u32::MAX, 2 * RUN_BYTES), None);
}
