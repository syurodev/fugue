use std::path::PathBuf;

use super::*;

fn chosen(path: impl Into<PathBuf>) -> Outcome {
    outcome(Dialog::Chosen(vec![path.into()]))
}

#[test]
fn a_chosen_path_becomes_the_value_unchanged() {
    assert!(chosen("/home/a/ key ") == Outcome::Set("/home/a/ key ".into()));
}

#[test]
fn a_path_the_field_would_change_is_refused() {
    assert!(chosen("/home/a\nb") == Outcome::Say(NOT_TEXT));
    assert!(chosen("/home/a\tb") == Outcome::Say(NOT_TEXT));
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        assert!(chosen(std::ffi::OsStr::from_bytes(b"/home/\xff")) == Outcome::Say(NOT_TEXT));
    }
}

#[test]
fn cancel_says_nothing_and_a_failure_says_one_sentence() {
    assert!(outcome(Dialog::Cancelled) == Outcome::Keep);
    assert!(outcome(Dialog::Failed) == Outcome::Say(DIALOG_FAILED));
}
