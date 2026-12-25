//! Stored items, their validation, and the display view and storage cut.

use std::borrow::Cow;

use fugue_platform::errcode::Code;

use crate::item::*;
use crate::view::{build_view, fit_storage, Redactor, ViewKind};

struct Mask;

impl Redactor for Mask {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        text.replace("cross-secret", "[masked]").into()
    }
}

#[test]
fn storage_fit_keeps_head_and_tail_within_the_limit() {
    let text = "αβγδεζηθ";
    let (got, truncated, size) = fit_storage(text.as_bytes(), 9);
    assert!(truncated && size == text.len() && got.len() <= 9 && std::str::from_utf8(&got).is_ok());
    assert!(text.as_bytes().starts_with(&got[..4]) && text.as_bytes().ends_with(&got[got.len() - 4..]));
    assert_eq!(fit_storage(b"short", 20), (b"short".to_vec(), false, 5));
    assert_eq!(fit_storage(b"short", 0), (Vec::new(), true, 5));
    assert_eq!(fit_storage(b"short", i64::MIN), (Vec::new(), true, 5));
    assert_eq!(fit_storage("aéxxxxézzz".as_bytes(), 5).0, b"azzz");
}

#[test]
fn views_redact_before_they_cut() {
    let content = format!("{}cross-secretend", "x".repeat(65_530));
    assert!(!build_view(ViewKind::Text, &content, &Mask).text.contains("cross-"));
    let tool = format!("{}cross-secret{}", "a".repeat(40_000), "z".repeat(32_762));
    let view = build_view(ViewKind::ToolOutput, &tool, &Mask);
    assert!(!view.text.contains("secret") && !view.text.contains("cross-"));
    let long = format!("{}tail", "a".repeat(70_000));
    let head = build_view(ViewKind::Text, &long, &Mask);
    assert_eq!((head.truncated, head.cut_at, head.omitted_bytes, head.text.len()), (true, 65_536, long.len() - 65_536, 65_536));
    let both = build_view(ViewKind::ToolOutput, &long, &Mask);
    assert_eq!((both.cut_at, both.omitted_bytes, both.text.len()), (32_768, long.len() - 65_536, 65_536));
    assert!(both.text.ends_with("tail"));
    assert_eq!(build_view(ViewKind::Text, "a\tb", &Mask).text, "a    b");
}

#[test]
fn an_unsupported_event_is_a_notice_with_its_raw_reference() {
    let item = Item::unsupported_event("item", "session", "turn", "raw");
    let Some(Metadata::Notice(metadata)) = &item.metadata else { panic!("no notice") };
    assert!(item.kind == Kind::Notice && item.raw_ref == "raw" && metadata.code == "unsupported_event");
    assert!(item.validate().is_ok());
}

fn notice() -> Item {
    Item::unsupported_event("i", "s", "t", "")
}

fn refused(item: &Item) -> bool {
    item.validate().is_err_and(|error| error.code() == Code::InvalidArgument)
}

#[test]
fn updates_keep_identity_and_raise_the_revision() {
    let old = Item { revision: 1, ..notice() };
    let next = Item { revision: 2, ..old.clone() };
    assert!(validate_update(&old, &next).is_ok());
    assert!(validate_update(&old, &Item { id: "other".into(), ..next }).is_err());
    assert!(validate_update(&old, &old).is_err());
}

#[test]
fn invalid_items_are_refused() {
    let tool = Metadata::ToolCall(ToolCallMetadata { status: "bad".into(), ..Default::default() });
    let cases = [
        Item { kind: Kind::Unknown, ..notice() },
        Item { kind: Kind::ToolCall, metadata: Some(tool), content: None, ..notice() },
        Item { content: Some(Content::ToolCall(Default::default())), ..notice() },
        Item { metadata: None, ..notice() },
        Item { id: String::new(), ..notice() },
        Item { session_id: String::new(), ..notice() },
        Item { content_original_size: -1, ..notice() },
        Item { raw_original_size: -1, ..notice() },
        Item { content_truncated: true, ..notice() },
        Item { raw_original_size: 1, ..notice() },
    ];
    for (index, item) in cases.iter().enumerate() {
        assert!(refused(item), "case {index}");
    }
}
