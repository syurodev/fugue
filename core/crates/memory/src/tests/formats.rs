//! The language check, the encoder and the decoder, against what the Go code did with the same
//! input.

use serde::Deserialize;
use serde_json::Value;

use crate::entry::{Author, Kind, Validity};
use crate::export::encode;
use crate::import::decode;
use crate::language::check_language;
use crate::sql::EntryRow;
use crate::yaml::emit::{mapping, Value as Yaml};
use crate::Time;

fn vectors<T: serde::de::DeserializeOwned>(text: &str) -> T {
    serde_json::from_str(text).unwrap_or_else(|err| panic!("vectors: {err}"))
}

#[test]
fn the_language_check_decides_as_go() {
    #[derive(Deserialize)]
    struct Case {
        text: String,
        ok: bool,
    }
    let cases: Vec<Case> = vectors(include_str!("../../testdata/language.json"));
    for case in cases {
        assert_eq!(check_language(&case.text).is_ok(), case.ok, "{:?}", case.text);
    }
}

#[derive(Deserialize)]
struct Anchor {
    root_name: String,
    rel_path: String,
    content_hash: String,
}

#[derive(Deserialize)]
struct Exported {
    id: String,
    kind: String,
    label: String,
    summary: String,
    body: String,
    keywords: Option<Vec<String>>,
    anchors: Option<Vec<Anchor>>,
    author: String,
    verified: bool,
    validity: String,
    invalid_reason: String,
    superseded_by: String,
    revision: u64,
    updated_at: String,
}

fn row(e: &Exported) -> EntryRow {
    EntryRow {
        id: e.id.clone(),
        workspace_id: String::new(),
        kind: Kind::parse(&e.kind).unwrap_or(Kind::Note),
        label: e.label.clone(),
        summary: e.summary.clone(),
        body: e.body.clone(),
        keywords: e.keywords.clone().unwrap_or_default(),
        anchors: e
            .anchors
            .iter()
            .flatten()
            .map(|a| crate::Anchor { root_name: a.root_name.clone(), rel_path: a.rel_path.clone(), content_hash: a.content_hash.clone() })
            .collect(),
        author: Author::parse(&e.author).unwrap_or(Author::User),
        verified: e.verified,
        validity: Validity::parse(&e.validity).unwrap_or(Validity::Valid),
        invalid_reason: e.invalid_reason.clone(),
        superseded_by: e.superseded_by.clone(),
        provenance: crate::Provenance::default(),
        revision: e.revision,
        updated_at: Time::parse_rfc3339(&e.updated_at).unwrap_or_default().millis(),
    }
}

#[derive(Deserialize)]
struct ExportCase {
    workspace: String,
    entries: Vec<Exported>,
    file: String,
    decoded: Value,
}

fn export_cases() -> Vec<ExportCase> {
    vectors(include_str!("../../testdata/export.json"))
}

/// The bytes Go wrote for every awkward value.
#[test]
fn the_encoder_writes_the_bytes_go_writes() {
    let cases = export_cases();
    let last = cases.len() - 1;
    for (at, case) in cases.iter().enumerate() {
        let start = Time::parse_rfc3339("2026-01-02T03:04:05Z").unwrap_or_default();
        let now = if at == last { Time { secs: 1_790_000_000, nanos: 0 } } else { Time { nanos: at as u32 * 1_000, ..start } };
        let rows: Vec<EntryRow> = case.entries.iter().map(row).collect();
        let file = encode(&case.workspace, now, &rows).unwrap_or_else(|err| panic!("encode: {err}"));
        assert_eq!(String::from_utf8_lossy(&file), case.file, "case {at}: {:?}", case.workspace);
    }
}

/// Texts near a number or a time: each is quoted exactly when Go quotes it.
#[test]
fn a_text_like_a_number_is_quoted_as_go_quotes_it() {
    let cases: Vec<[String; 2]> = vectors(include_str!("../../testdata/scalars.json"));
    assert!(cases.len() > 3_000, "{}", cases.len());
    for [text, written] in cases {
        assert_eq!(mapping(&[("k", Yaml::Text(&text))]), written, "{text:?}");
    }
}

/// Go's own files read back here as Go reads them.
#[test]
fn the_decoder_reads_what_go_wrote() {
    for case in export_cases() {
        check_decoded(&case.workspace, &case.file, &case.decoded);
    }
}

/// Files a person edited: the same refusals, the same blocks, the same reasons.
#[test]
fn the_decoder_takes_and_refuses_what_go_does() {
    let cases: Vec<Value> = vectors(include_str!("../../testdata/decode.json"));
    for case in cases {
        check_decoded(case["name"].as_str().unwrap_or_default(), case["file"].as_str().unwrap_or_default(), &case);
    }
}

/// The exports of Go, of one entry each, where its decoder rejects the entry, looks for the next
/// marker inside the body and takes what it finds there for one more.
const QUOTED_IN_A_BODY: [&str; 2] = ["\nlead", " lead\nx"];

/// The cases of the Go vectors where a block cannot be skipped by its length.
const STOPS: [&str; 13] = [
    "cut character",
    "empty meta",
    "long body",
    "many open fences",
    "negative body",
    "no body_bytes",
    "no close",
    "no fence",
    "no heading",
    "open fence",
    "quoted count",
    "short body",
    "yaml not a map",
];

fn check_decoded(name: &str, file: &str, case: &Value) {
    let error = case["error"].as_str().unwrap_or_default();
    let decoded = match decode::file(file.as_bytes()) {
        Ok(decoded) => decoded,
        Err(failure) => {
            assert_eq!(failure.error.message(), error, "{name:?}");
            return;
        }
    };
    assert_eq!(error, "", "{name:?}: Go refuses the file");
    assert_eq!(decoded.workspace, case["workspace"].as_str().unwrap_or_default(), "{name:?}");
    assert_eq!(Some(decoded.exported_at.millis()), case["exported_ms"].as_i64(), "{name:?}");
    let wanted = case["blocks"].as_array().cloned().unwrap_or_default();
    // Go looks for the next marker after a block it cannot skip; this reader stops there.
    assert_eq!(decoded.damaged, STOPS.contains(&name), "{name:?}: damaged");
    match decoded.damaged {
        true => assert!(decoded.blocks.len() <= wanted.len(), "{name:?}: blocks"),
        false => assert_eq!(decoded.blocks.len() + usize::from(QUOTED_IN_A_BODY.contains(&name)), wanted.len(), "{name:?}: blocks"),
    }
    for (block, want) in decoded.blocks.iter().zip(wanted) {
        assert_eq!(block.label, want["label"].as_str().unwrap_or_default(), "{name:?}");
        let reason = block.entry.as_ref().err().map(String::as_str).unwrap_or_default();
        let go = want["reason"].as_str().unwrap_or_default();
        // An entry Go refuses too, for what it then reads, is refused here for how it is written.
        if !(reason.starts_with("entry has a multi-line keyword or anchor") && !go.is_empty()) {
            assert_eq!(reason, go, "{name:?}");
        }
        let Ok(got) = &block.entry else { continue };
        let entry = &want["entry"];
        let text = |field: &str| entry[field].as_str().unwrap_or_default().to_owned();
        let wanted_text = [text("ID"), text("Label"), text("Summary"), text("Body")];
        assert_eq!([&got.id, &got.label, &got.summary, &got.body], wanted_text.each_ref(), "{name:?}");
        let keywords: Vec<&str> = entry["Keywords"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        assert_eq!(got.keywords, keywords, "{name:?}");
        let anchor = |a: &Value| ["root_name", "rel_path", "content_hash"].map(|field| a[field].as_str().unwrap_or_default().to_owned());
        let anchors: Vec<[String; 3]> = entry["Anchors"].as_array().into_iter().flatten().map(anchor).collect();
        let got_anchors: Vec<[String; 3]> =
            got.anchors.iter().map(|a| [a.root_name.clone(), a.rel_path.clone(), a.content_hash.clone()]).collect();
        assert_eq!(got_anchors, anchors, "{name:?}");
        let words = [got.kind.as_str(), got.author.as_str(), got.validity.as_str(), &got.invalid_reason, &got.superseded_by];
        let wanted_words = [text("Kind"), text("Author"), text("Validity"), text("InvalidReason"), text("SupersededBy")];
        assert_eq!(words, wanted_words.each_ref().map(String::as_str), "{name:?}");
        assert_eq!(Some(got.verified), entry["Verified"].as_bool(), "{name:?}");
        assert_eq!(Some(got.updated_at.millis()), want["updated_ms"].as_i64(), "{name:?}");
        assert_eq!(Some(got.revision), entry["Revision"].as_u64(), "{name:?}");
    }
}
