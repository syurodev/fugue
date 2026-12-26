//! The arguments of a tool call, which come from a model: unknown fields are refused, so that
//! naming a workspace or a session in them is an error.

use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::entry::AnchorInput;
use crate::error::{invalid, Failure};
use crate::text;

fn read<T: DeserializeOwned>(arguments: &str) -> Result<T, Failure> {
    // The parse error is dropped: it may quote the arguments.
    serde_json::from_str(arguments).map_err(|_| invalid("tool arguments do not match the tool schema"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

pub(super) fn empty(arguments: &str) -> Result<(), Failure> {
    read::<Empty>(arguments).map(drop)
}

/// A `null` is the field left out, as for the Go host.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSearch {
    query: Option<String>,
    kind: Option<String>,
    include_invalid: Option<bool>,
    limit: Option<i64>,
}

pub(super) struct SearchArgs {
    pub(super) query: String,
    pub(super) kind: String,
    pub(super) include_invalid: bool,
    pub(super) limit: usize,
}

impl SearchArgs {
    pub(super) fn read(arguments: &str) -> Result<Self, Failure> {
        let raw: RawSearch = read(arguments)?;
        let query = raw.query.unwrap_or_default();
        if text::blank(&query) {
            return Err(invalid("query is required"));
        }
        Ok(Self {
            query,
            kind: raw.kind.unwrap_or_default(),
            include_invalid: raw.include_invalid.unwrap_or_default(),
            limit: usize::try_from(raw.limit.unwrap_or_default()).unwrap_or_default(),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGet {
    id: Option<String>,
    label: Option<String>,
}

pub(super) struct GetArgs {
    pub(super) id: String,
    pub(super) label: String,
}

impl GetArgs {
    pub(super) fn read(arguments: &str) -> Result<Self, Failure> {
        let raw: RawGet = read(arguments)?;
        let args = Self { id: raw.id.unwrap_or_default(), label: raw.label.unwrap_or_default() };
        if text::blank(&args.id) && text::blank(&args.label) {
            return Err(invalid("either id or label is required"));
        }
        Ok(args)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAnchor {
    root_name: Option<String>,
    rel_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWrite {
    op: Option<String>,
    id: Option<String>,
    revision: Option<u64>,
    kind: Option<String>,
    label: Option<String>,
    summary: Option<String>,
    body: Option<String>,
    keywords: Option<Vec<String>>,
    anchors: Option<Vec<RawAnchor>>,
    reason: Option<String>,
    superseded_by: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum WriteOp {
    Add,
    Update,
    Invalidate,
}

pub(super) struct WriteArgs {
    pub(super) op: WriteOp,
    pub(super) id: String,
    pub(super) revision: u64,
    pub(super) kind: String,
    pub(super) label: String,
    pub(super) summary: String,
    pub(super) body: String,
    pub(super) keywords: Vec<String>,
    pub(super) anchors: Vec<AnchorInput>,
    pub(super) reason: String,
    pub(super) superseded_by: String,
}

impl WriteArgs {
    pub(super) fn read(arguments: &str) -> Result<Self, Failure> {
        let raw: RawWrite = read(arguments)?;
        let op = match raw.op.as_deref() {
            Some("add") => WriteOp::Add,
            Some("update") => WriteOp::Update,
            Some("invalidate") => WriteOp::Invalidate,
            _ => return Err(invalid("op must be add, update, or invalidate")),
        };
        let anchors = raw
            .anchors
            .unwrap_or_default()
            .into_iter()
            .map(|a| AnchorInput { root_name: a.root_name.unwrap_or_default(), rel_path: a.rel_path.unwrap_or_default() })
            .collect();
        Ok(Self {
            op,
            id: raw.id.unwrap_or_default(),
            revision: raw.revision.unwrap_or_default(),
            kind: raw.kind.unwrap_or_default(),
            label: raw.label.unwrap_or_default(),
            summary: raw.summary.unwrap_or_default(),
            body: raw.body.unwrap_or_default(),
            keywords: raw.keywords.unwrap_or_default(),
            anchors,
            reason: raw.reason.unwrap_or_default(),
            superseded_by: raw.superseded_by.unwrap_or_default(),
        })
    }
}
