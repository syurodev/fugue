use prost::Message;

use super::*;
use crate::allowlist::{check, CallKind, CHECK_ATTACHMENTS, SEND};
use crate::composer::MAX_PROMPT_BYTES;

fn upload(bytes: usize) -> Upload {
    Upload { name: "é".repeat(100), media_type: "application/pdf".into(), reference: None, data: Bytes::from(vec![0u8; bytes]) }
}

#[test]
fn the_most_the_host_takes_fits_the_send_row_and_one_more_mebibyte_does_not() {
    let mib = 1024 * 1024;
    // Ten files of 25 MiB together, with the longest names, and the longest text.
    let files: Vec<Upload> = (0..10).map(|_| upload(25 * mib / 10)).collect();
    let request = pb::SendRequest {
        command_id: "c".repeat(36),
        session_id: "s".repeat(256),
        text: "x".repeat(MAX_PROMPT_BYTES),
        attachments: wire(files).0,
        compaction: false,
        files: Vec::new(),
    };
    assert!(check(SEND, CallKind::Unary, request.encoded_len()).is_ok());
    assert!(check(SEND, CallKind::Unary, request.encoded_len() + mib).is_err());
    // With as many references as a message takes, their names and paths at the most.
    let path = "p".repeat(MAX_REFERENCE_TOTAL_BYTES / MAX_CHECK_FILES - 255);
    let reference = pb::FileReference { name: "n".repeat(255), path, kind: pb::FileReferenceKind::File as i32, size: i64::MAX };
    let request = pb::SendRequest { files: vec![reference; MAX_CHECK_FILES], ..request };
    assert!(check(SEND, CallKind::Unary, request.encoded_len()).is_ok(), "{}", request.encoded_len());
}

#[test]
fn the_largest_check_fits_its_row() {
    let file =
        pb::AttachmentCandidate { name: "n".repeat(MAX_FILE_FIELD_BYTES), media_type: "m".repeat(MAX_FILE_FIELD_BYTES), size: i64::MAX };
    let request = pb::CheckAttachmentsRequest { vendor: 1, files: vec![file; MAX_CHECK_FILES] };
    assert!(check(CHECK_ATTACHMENTS, CallKind::Unary, request.encoded_len()).is_ok());
}

#[test]
fn text_is_capped_with_or_without_files_and_a_file_alone_is_a_turn() {
    assert!(input("", &[upload(1)]).is_ok());
    assert!(input("", &[]).is_err());
    assert!(input(&"x".repeat(MAX_PROMPT_BYTES + 1), &[upload(1)]).is_err());
}

#[test]
fn neither_a_name_nor_a_byte_reaches_debug_text() {
    let secret = "secret-name.txt";
    let upload =
        Upload { name: secret.into(), media_type: "text/plain".into(), reference: None, data: Bytes::from_static(b"secret bytes") };
    let attachment = wire(vec![upload.clone()]).0.remove(0);
    let candidate = FileCandidate { name: secret.into(), media_type: String::new(), size: 3 };
    let verdict = FileVerdict { name: secret.into(), media_type: String::new(), kind: FileKind::Text, error: secret.into() };
    let request = pb::SendRequest {
        command_id: "c".into(),
        session_id: "s".into(),
        text: String::new(),
        attachments: vec![attachment],
        compaction: false,
        files: Vec::new(),
    };
    for text in [format!("{upload:?}"), format!("{candidate:?}"), format!("{verdict:?}"), format!("{request:?}")] {
        assert!(!text.contains("secret"), "{text}");
    }
}

#[test]
fn a_verdict_keeps_the_hosts_name_type_kind_and_words() {
    let got = verdict(pb::AttachmentVerdict {
        name: "a.pdf".into(),
        media_type: "application/pdf".into(),
        kind: pb::AttachmentKind::Pdf as i32,
        error: "This vendor does not support PDF attachments.".into(),
    });
    assert_eq!((got.kind, got.name.as_str()), (FileKind::Pdf, "a.pdf"));
    assert_eq!(got.error, "This vendor does not support PDF attachments.");
}

#[test]
fn a_compaction_is_the_vendors_command_alone_marked_as_one() {
    let request = super::compaction_request("c1", "s1");
    assert_eq!((request.command_id.as_str(), request.session_id.as_str(), request.text.as_str()), ("c1", "s1", "/compact"));
    assert!(request.compaction && request.attachments.is_empty());
}

#[test]
fn a_reference_goes_apart_from_the_bytes_and_shows_no_path() {
    let reference = |path: &str, folder| PathRef { path: path.into(), line: path.into(), folder, size: 7 };
    let named = |name: &str, r| Upload { name: name.into(), reference: Some(r), ..Upload::default() };
    let sent = vec![named("a secret", reference("/w/a secret", false)), upload(1), named("dir", reference("/w/dir", true))];
    let (attachments, references) = wire(sent.clone());
    assert_eq!((attachments.len(), references.len()), (1, 2));
    let kinds: Vec<_> = references.iter().map(|r| (r.path.as_str(), r.kind(), r.size)).collect();
    let want = [("/w/a secret", pb::FileReferenceKind::File, 7), ("/w/dir", pb::FileReferenceKind::Folder, 7)];
    assert_eq!(kinds, want);
    for text in [format!("{sent:?}"), format!("{:?}", sent[0].reference)] {
        assert!(!text.contains("secret"), "{text}");
    }
}
