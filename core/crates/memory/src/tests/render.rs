//! What a model reads, byte for byte as the Go host writes it, with the same nonces, and the
//! tool declarations.

use std::sync::atomic::{AtomicU8, Ordering};

use fugue_interaction::RiskLevel;
use fugue_platform::ids::{Random, RandomError};
use serde_json::Value;

use crate::agent::render;
use crate::entry::{Anchor, AnchorStatus, Author, Entry, Freshness, Kind, Validity};
use crate::overview::{Overview, OverviewBlock, OverviewLine};
use crate::search::{SearchResult, SearchResults};
use crate::{instructions_preamble, ToolName};

/// The bytes 0, 1, 2, ..., as the recording read them.
#[derive(Default)]
struct Counting(AtomicU8);

impl Random for Counting {
    fn fill(&self, buf: &mut [u8]) -> Result<(), RandomError> {
        for byte in buf {
            *byte = self.0.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

fn text(value: &Value, field: &str) -> String {
    value[field].as_str().unwrap_or_default().to_owned()
}

fn list<'a>(value: &'a Value, field: &str) -> impl Iterator<Item = &'a Value> {
    value[field].as_array().into_iter().flatten()
}

fn flag(value: &Value, field: &str) -> bool {
    value[field].as_bool().unwrap_or_default()
}

fn author(value: &Value) -> Author {
    Author::parse(&text(value, "author")).unwrap_or(Author::User)
}

fn freshness(value: &Value) -> Freshness {
    Freshness::parse(&text(value, "freshness")).unwrap_or(Freshness::Unknown)
}

fn kind(value: &Value) -> Kind {
    Kind::parse(&text(value, "kind")).unwrap_or(Kind::Note)
}

fn revision(value: &Value) -> u64 {
    value["revision"].as_u64().unwrap_or_default()
}

fn overview(value: &Value) -> Overview {
    let blocks = list(value, "blocks").map(|b| OverviewBlock {
        id: text(b, "id"),
        label: text(b, "label"),
        summary: text(b, "summary"),
        body: text(b, "body"),
        author: author(b),
        verified: flag(b, "verified"),
        freshness: freshness(b),
        revision: revision(b),
    });
    let lines = list(value, "index_lines").map(|l| OverviewLine {
        id: text(l, "id"),
        label: text(l, "label"),
        kind: kind(l),
        summary: text(l, "summary"),
        author: author(l),
        verified: flag(l, "verified"),
        freshness: freshness(l),
        revision: revision(l),
    });
    let omitted = value["omitted_count"].as_u64().unwrap_or_default() as usize;
    Overview { blocks: blocks.collect(), lines: lines.collect(), omitted }
}

fn results(value: &Value) -> SearchResults {
    let results = list(value, "results").map(|r| SearchResult {
        id: text(r, "id"),
        label: text(r, "label"),
        kind: kind(r),
        summary: text(r, "summary"),
        snippet: text(r, "snippet"),
        author: author(r),
        verified: flag(r, "verified"),
        freshness: freshness(r),
        revision: revision(r),
        validity: Validity::Valid,
        approximate: flag(r, "approximate"),
        score: 0.0,
    });
    SearchResults { results: results.collect(), approximate: flag(value, "approximate"), old_cut: None }
}

fn entry(value: &Value) -> Entry {
    let statuses = list(value, "anchor_statuses").map(|s| AnchorStatus {
        anchor: Anchor { root_name: text(s, "root_name"), rel_path: text(s, "rel_path"), content_hash: text(s, "content_hash") },
        freshness: freshness(s),
    });
    Entry {
        id: text(value, "id"),
        workspace_id: String::new(),
        kind: kind(value),
        label: text(value, "label"),
        summary: text(value, "summary"),
        body: text(value, "body"),
        keywords: Vec::new(),
        anchors: Vec::new(),
        anchor_statuses: statuses.collect(),
        author: author(value),
        verified: flag(value, "verified"),
        validity: Validity::parse(&text(value, "validity")).unwrap_or(Validity::Valid),
        invalid_reason: String::new(),
        superseded_by: String::new(),
        provenance: crate::Provenance::default(),
        revision: revision(value),
        updated_at: crate::Time::default(),
        freshness: freshness(value),
    }
}

#[test]
fn a_model_reads_what_the_go_host_writes() {
    let go: Value = serde_json::from_str(include_str!("../../testdata/render.json")).unwrap_or_else(|err| panic!("render.json: {err}"));
    assert_eq!(instructions_preamble(), text(&go, "preamble"));
    let fail = |err| panic!("render: {err}");
    for (at, value) in list(&go, "overview").enumerate() {
        let shown = render::overview(&overview(value), &Counting::default()).unwrap_or_else(fail);
        assert_eq!(Value::from(shown), go["shown"][at], "overview {at}");
        let told = render::instructions(&instructions_preamble(), &overview(value), &Counting::default()).unwrap_or_else(fail);
        assert_eq!(Value::from(told), go["told"][at], "instructions {at}");
    }
    for (at, value) in list(&go, "search").enumerate() {
        let found = render::search(&results(value), &Counting::default()).unwrap_or_else(fail);
        assert_eq!(Value::from(found), go["found"][at], "search {at}");
    }
    for (at, value) in list(&go, "entries").enumerate() {
        let read = render::entry(&entry(value), &Counting::default()).unwrap_or_else(fail);
        assert_eq!(Value::from(read), go["read"][at], "entry {at}");
    }
}

#[test]
fn the_tools_are_declared_as_the_go_host_declares_them() {
    let go: Value = serde_json::from_str(include_str!("../../testdata/render.json")).unwrap_or_else(|err| panic!("render.json: {err}"));
    assert_eq!(list(&go, "tools").count(), ToolName::ALL.len());
    for (want, name) in list(&go, "tools").zip(ToolName::ALL) {
        let tool = name.tool();
        assert_eq!(tool.name, text(want, "name"));
        // fugue-hostd says what an update does (FUG-657); the Go host does not.
        let replaces = " An update replaces the whole entry: a body, keywords or anchors you leave out are removed.";
        assert_eq!(tool.description.replacen(replaces, "", 1), text(want, "description"));
        assert_eq!(tool.description.contains(replaces), name == ToolName::Write);
        assert_eq!(tool.input_schema, text(want, "schema"));
        let risk = match tool.descriptor.risk {
            RiskLevel::Read => "read",
            RiskLevel::Write => "write",
            RiskLevel::Destructive | RiskLevel::External => "other",
        };
        assert_eq!(risk, text(want, "risk"), "{}", tool.name);
    }
}
