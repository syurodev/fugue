use bytes::Bytes;
use fugue_hostlink::{FileKind, FileVerdict, VendorKind};

use super::*;

pub(crate) fn offered(name: &str) -> Result<Offered, String> {
    let bytes = Bytes::from_static(b"body");
    Ok(Offered { name: name.into(), media_type: String::new(), size: 4, source: FileSource::Memory(bytes) })
}

pub(crate) fn ok(name: &str) -> FileVerdict {
    FileVerdict { name: name.into(), media_type: "text/plain".into(), kind: FileKind::Text, error: String::new() }
}

pub(crate) fn no(name: &str, why: &str) -> FileVerdict {
    FileVerdict { error: why.into(), ..ok(name) }
}

pub(crate) fn bytes() -> ReadFile {
    ReadFile { data: Bytes::from_static(b"body"), thumb: None }
}

/// A tray with `names` accepted and read.
fn ready(names: &[&str]) -> Tray {
    let mut tray = Tray::default();
    tray.prepare();
    tray.offered(names.iter().map(|n| offered(n)).collect());
    let (ticket, _) = tray.check_due(VendorKind::Claude).unwrap();
    for job in tray.checked(ticket, Ok(names.iter().map(|n| ok(n)).collect())) {
        tray.read(job.id, Ok(bytes()));
    }
    tray
}

#[test]
fn nothing_is_read_until_the_host_accepts_and_sending_waits_for_both() {
    let mut tray = Tray::default();
    tray.prepare();
    assert_eq!(tray.block().as_deref(), Some("Checking files\u{2026}"));
    tray.offered(vec![offered("a.txt"), offered("b.bin")]);
    let (ticket, asked) = tray.check_due(VendorKind::Claude).unwrap();
    assert_eq!(asked.iter().map(|f| (f.name.as_str(), f.size)).collect::<Vec<_>>(), [("a.txt", 4), ("b.bin", 4)]);
    assert!(tray.check_due(VendorKind::Claude).is_none(), "one question at a time");
    let jobs = tray.checked(ticket, Ok(vec![ok("a.txt"), no("b.bin", "\"b.bin\" has an unsupported file type.")]));
    assert_eq!(jobs.len(), 1, "only the accepted file is read");
    assert_eq!(tray.notice(), Some("\"b.bin\" has an unsupported file type."));
    assert_eq!(tray.block().as_deref(), Some("Reading files\u{2026}"));
    assert!(tray.uploads(true).is_empty() && tray.pending());
    tray.read(jobs[0].id, Ok(bytes()));
    assert!(tray.block().is_none() && !tray.pending());
    assert_eq!(tray.uploads(true).len(), 1);
}

#[test]
fn attached_files_are_asked_first_and_a_new_vendor_can_refuse_one() {
    let mut tray = ready(&["a.pdf"]);
    assert!(tray.check_due(VendorKind::Claude).is_none(), "nothing new, same vendor");
    let (ticket, _) = tray.check_due(VendorKind::Codex).unwrap();
    assert!(tray.block().is_some());
    assert!(tray.checked(ticket, Ok(vec![no("a.pdf", "This vendor does not support PDF attachments.")])).is_empty());
    // It stays, marked, and blocks with the host's words.
    assert_eq!(tray.items().len(), 1);
    assert_eq!(tray.items()[0].state(), FileState::Refused);
    assert_eq!(tray.block().as_deref(), Some("This vendor does not support PDF attachments."));
    assert!(tray.check_due(VendorKind::Codex).is_none(), "asked once per vendor");
    // Back to a vendor that takes it.
    let (ticket, _) = tray.check_due(VendorKind::Claude).unwrap();
    tray.checked(ticket, Ok(vec![ok("a.pdf")]));
    assert!(tray.block().is_none());
}

#[test]
fn a_failed_question_keeps_what_was_attached_and_says_so() {
    let mut tray = ready(&["a.txt"]);
    tray.prepare();
    tray.offered(vec![offered("b.txt")]);
    let (ticket, asked) = tray.check_due(VendorKind::Claude).unwrap();
    assert_eq!(asked[0].name, "a.txt");
    tray.checked(ticket, Err(()));
    assert_eq!(tray.items().iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["a.txt"]);
    assert_eq!(tray.notice(), Some(CHECK_FAILED));
    assert!(tray.block().is_none() && tray.check_due(VendorKind::Claude).is_none(), "no loop");
}

#[test]
fn an_answer_to_an_old_question_changes_nothing() {
    let mut tray = ready(&["a.txt"]);
    assert!(tray.checked(next_id(), Ok(vec![no("a.txt", "no")])).is_empty());
    assert!(tray.block().is_none());
}

#[test]
fn a_question_names_at_most_the_bound() {
    let mut tray = Tray::default();
    tray.prepare();
    tray.offered((0..MAX_CHECK_FILES + 3).map(|i| offered(&format!("{i}.txt"))).collect());
    assert_eq!(tray.items().len(), MAX_CHECK_FILES);
    assert_eq!(tray.notice(), Some(TOO_MANY));
    assert!(TOO_MANY.contains(&fugue_hostlink::MAX_CHECK_FILES.to_string()), "the notice names the limit");
}

#[test]
fn only_what_was_sent_leaves_and_removal_forgets_a_read_in_flight() {
    let mut tray = ready(&["a.txt", "b.txt"]);
    let first = tray.ids()[0];
    tray.sent(&[first]);
    assert_eq!(tray.items().len(), 1);
    tray.remove(tray.ids()[0]);
    tray.read(first, Ok(bytes()));
    assert!(tray.is_empty());
}

#[test]
fn a_merge_keeps_both_and_asks_about_them_together() {
    let mut here = ready(&["b.txt"]);
    here.merge(ready(&["a.txt"]));
    assert_eq!(here.items().iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["a.txt", "b.txt"]);
    let (_, asked) = here.check_due(VendorKind::Claude).unwrap();
    assert_eq!(asked.len(), 2);
}

#[test]
fn a_move_to_another_composer_keeps_only_what_is_read() {
    let mut tray = ready(&["a.txt"]);
    tray.prepare();
    tray.offered(vec![offered("b.txt")]);
    let moved = tray.settled();
    assert_eq!(moved.items().len(), 1);
    assert!(!moved.pending());
    assert_eq!(moved.notice(), Some(NOT_CARRIED));
    assert_eq!(moved.held_bytes(), 4);
}

#[test]
fn a_reference_is_never_asked_about_or_read() {
    let reference = fugue_hostlink::PathRef { path: "/w/a".into(), line: "/w/a".into(), folder: false, size: 1 };
    let named = Offered { name: "a".into(), media_type: String::new(), size: 1, source: FileSource::Named(reference) };
    let mut tray = Tray::default();
    tray.prepare();
    tray.offered(vec![Ok(named), offered("b.png")]);
    let (ticket, asked) = tray.check_due(VendorKind::Claude).unwrap();
    assert_eq!(asked.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["b.png"]);
    assert_eq!(tray.checked(ticket, Ok(vec![ok("b.png")])).len(), 1);
    // Another vendor asks again, still about the image alone.
    let (_, again) = tray.check_due(VendorKind::Codex).unwrap();
    assert_eq!(again.len(), 1);
}

/// A file named by a path of `bytes` bytes, its name "n".
fn named_of(bytes: usize) -> Result<Offered, String> {
    let reference = fugue_hostlink::PathRef { path: "p".repeat(bytes), line: String::new(), folder: false, size: 0 };
    Ok(Offered { name: "n".into(), media_type: String::new(), size: 0, source: FileSource::Named(reference) })
}

#[test]
fn paths_too_long_together_are_refused_at_the_drop_by_name() {
    let mut tray = Tray::default();
    tray.prepare();
    let half = fugue_hostlink::MAX_REFERENCE_TOTAL_BYTES / 2 - 1;
    tray.offered(vec![named_of(half), named_of(half)]);
    assert_eq!((tray.items().len(), tray.notice()), (2, None), "at the limit");
    tray.offered(vec![named_of(1)]);
    assert_eq!(tray.items().len(), 2);
    assert!(tray.notice().is_some_and(|why| why.starts_with("\"n\" was not added")));
}
