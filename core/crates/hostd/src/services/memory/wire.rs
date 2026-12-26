//! Between the records of `fugue-memory` and the messages of `fugue.memory.v1`: the port of
//! `memory_proto.go`. An empty message the Go host sends is sent here too.

use fugue_memory::{
    Anchor, Author, Choice, Entry, Freshness, HistoryEntry, ImportChoice, ImportClass, Kind, Operation, PreviewItem, Provenance,
    SearchResult, Time, Validity,
};
use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::memory::v1 as pb;
use fugue_rpc::RpcResult;

use crate::errors::rpc_error;

pub(super) fn invalid(message: &str) -> fugue_rpc::RpcError {
    rpc_error(&Error::new(Code::InvalidArgument, message))
}

/// `None` for unspecified.
pub(super) fn kind(value: Option<pb::MemoryKind>) -> RpcResult<Option<Kind>> {
    use pb::MemoryKind as K;
    Ok(match value.ok_or_else(|| invalid("unknown memory kind"))? {
        K::MEMORY_KIND_UNSPECIFIED => None,
        K::MEMORY_KIND_PINNED => Some(Kind::Pinned),
        K::MEMORY_KIND_FACT => Some(Kind::Fact),
        K::MEMORY_KIND_DECISION => Some(Kind::Decision),
        K::MEMORY_KIND_CONVENTION => Some(Kind::Convention),
        K::MEMORY_KIND_HOWTO => Some(Kind::Howto),
        K::MEMORY_KIND_NOTE => Some(Kind::Note),
    })
}

pub(super) fn author(value: Option<pb::MemoryAuthor>) -> RpcResult<Option<Author>> {
    use pb::MemoryAuthor as A;
    Ok(match value.ok_or_else(|| invalid("unknown memory author"))? {
        A::MEMORY_AUTHOR_UNSPECIFIED => None,
        A::MEMORY_AUTHOR_USER => Some(Author::User),
        A::MEMORY_AUTHOR_AGENT => Some(Author::Agent),
    })
}

pub(super) fn validity(value: Option<pb::MemoryValidity>) -> RpcResult<Option<Validity>> {
    use pb::MemoryValidity as V;
    Ok(match value.ok_or_else(|| invalid("unknown memory validity"))? {
        V::MEMORY_VALIDITY_UNSPECIFIED => None,
        V::MEMORY_VALIDITY_VALID => Some(Validity::Valid),
        V::MEMORY_VALIDITY_SUPERSEDED => Some(Validity::Superseded),
        V::MEMORY_VALIDITY_INVALID => Some(Validity::Invalid),
    })
}

pub(super) fn choice(value: pb::MemoryImportItemChoice) -> RpcResult<Choice> {
    use pb::MemoryImportChoice as C;
    let choice = match value.choice.as_known().ok_or_else(|| invalid("unknown memory import choice"))? {
        C::MEMORY_IMPORT_CHOICE_UNSPECIFIED => None,
        C::MEMORY_IMPORT_CHOICE_KEEP_LOCAL => Some(ImportChoice::KeepLocal),
        C::MEMORY_IMPORT_CHOICE_TAKE_IMPORTED => Some(ImportChoice::TakeImported),
        C::MEMORY_IMPORT_CHOICE_KEEP_BOTH => Some(ImportChoice::KeepBoth),
        C::MEMORY_IMPORT_CHOICE_SKIP => Some(ImportChoice::Skip),
        C::MEMORY_IMPORT_CHOICE_RENAME => Some(ImportChoice::Rename),
    };
    Ok(Choice { item_id: value.item_id, choice, new_label: value.new_label })
}

fn wire_kind(value: Kind) -> pb::MemoryKind {
    use pb::MemoryKind as K;
    match value {
        Kind::Pinned => K::MEMORY_KIND_PINNED,
        Kind::Fact => K::MEMORY_KIND_FACT,
        Kind::Decision => K::MEMORY_KIND_DECISION,
        Kind::Convention => K::MEMORY_KIND_CONVENTION,
        Kind::Howto => K::MEMORY_KIND_HOWTO,
        Kind::Note => K::MEMORY_KIND_NOTE,
    }
}

fn wire_author(value: Author) -> pb::MemoryAuthor {
    match value {
        Author::User => pb::MemoryAuthor::MEMORY_AUTHOR_USER,
        Author::Agent => pb::MemoryAuthor::MEMORY_AUTHOR_AGENT,
    }
}

fn wire_validity(value: Validity) -> pb::MemoryValidity {
    match value {
        Validity::Valid => pb::MemoryValidity::MEMORY_VALIDITY_VALID,
        Validity::Superseded => pb::MemoryValidity::MEMORY_VALIDITY_SUPERSEDED,
        Validity::Invalid => pb::MemoryValidity::MEMORY_VALIDITY_INVALID,
    }
}

fn wire_freshness(value: Freshness) -> pb::MemoryFreshness {
    match value {
        Freshness::Fresh => pb::MemoryFreshness::MEMORY_FRESHNESS_FRESH,
        Freshness::Stale => pb::MemoryFreshness::MEMORY_FRESHNESS_STALE,
        Freshness::Unknown => pb::MemoryFreshness::MEMORY_FRESHNESS_UNKNOWN,
    }
}

fn wire_operation(value: Operation) -> pb::MemoryOperation {
    use pb::MemoryOperation as O;
    match value {
        Operation::Add => O::MEMORY_OPERATION_ADD,
        Operation::Update => O::MEMORY_OPERATION_UPDATE,
        Operation::Invalidate => O::MEMORY_OPERATION_INVALIDATE,
        Operation::Restore => O::MEMORY_OPERATION_RESTORE,
        Operation::Verify => O::MEMORY_OPERATION_VERIFY,
    }
}

fn wire_class(value: ImportClass) -> pb::MemoryImportClass {
    use pb::MemoryImportClass as C;
    match value {
        ImportClass::Add => C::MEMORY_IMPORT_CLASS_ADD,
        ImportClass::Skip => C::MEMORY_IMPORT_CLASS_SKIP,
        ImportClass::Conflict => C::MEMORY_IMPORT_CLASS_CONFLICT,
        ImportClass::LabelConflict => C::MEMORY_IMPORT_CLASS_LABEL_CONFLICT,
        ImportClass::Rejected => C::MEMORY_IMPORT_CLASS_REJECTED,
    }
}

fn wire_choice(value: ImportChoice) -> pb::MemoryImportChoice {
    use pb::MemoryImportChoice as C;
    match value {
        ImportChoice::KeepLocal => C::MEMORY_IMPORT_CHOICE_KEEP_LOCAL,
        ImportChoice::TakeImported => C::MEMORY_IMPORT_CHOICE_TAKE_IMPORTED,
        ImportChoice::KeepBoth => C::MEMORY_IMPORT_CHOICE_KEEP_BOTH,
        ImportChoice::Skip => C::MEMORY_IMPORT_CHOICE_SKIP,
        ImportChoice::Rename => C::MEMORY_IMPORT_CHOICE_RENAME,
    }
}

fn anchors(values: Vec<Anchor>) -> Vec<pb::MemoryAnchor> {
    values
        .into_iter()
        .map(|a| pb::MemoryAnchor { root_name: a.root_name, rel_path: a.rel_path, content_hash: a.content_hash, ..Default::default() })
        .collect()
}

fn provenance(value: Provenance) -> pb::MemoryProvenance {
    pb::MemoryProvenance {
        principal: value.principal,
        session_id: value.session_id,
        role: value.role,
        run_id: value.run_id,
        import_file: value.import_file,
        ..Default::default()
    }
}

pub(super) fn entry(value: Entry) -> pb::MemoryEntry {
    let statuses = value.anchor_statuses.into_iter().map(|status| pb::MemoryAnchorStatus {
        root_name: status.anchor.root_name,
        rel_path: status.anchor.rel_path,
        content_hash: status.anchor.content_hash,
        freshness: wire_freshness(status.freshness).into(),
        ..Default::default()
    });
    let mut out = pb::MemoryEntry {
        id: value.id,
        workspace_id: value.workspace_id,
        kind: wire_kind(value.kind).into(),
        label: value.label,
        summary: value.summary,
        body: value.body,
        keywords: value.keywords,
        anchors: anchors(value.anchors),
        anchor_statuses: statuses.collect(),
        author: wire_author(value.author).into(),
        verified: value.verified,
        validity: wire_validity(value.validity).into(),
        invalid_reason: value.invalid_reason,
        superseded_by: value.superseded_by,
        revision: value.revision,
        freshness: wire_freshness(value.freshness).into(),
        ..Default::default()
    };
    *out.provenance.get_or_insert_default() = provenance(value.provenance);
    let updated = out.updated_at.get_or_insert_default();
    (updated.seconds, updated.nanos) = stamp(value.updated_at);
    out
}

pub(super) fn stamp(time: Time) -> (i64, i32) {
    (time.secs, i32::try_from(time.nanos).unwrap_or(0))
}

pub(super) fn history(value: HistoryEntry) -> pb::MemoryHistoryEntry {
    let row = value.entry;
    let mut out = pb::MemoryHistoryEntry {
        history_id: value.history_id,
        entry_id: row.id,
        workspace_id: row.workspace_id,
        revision: row.revision,
        op: wire_operation(value.op).into(),
        kind: wire_kind(row.kind).into(),
        label: row.label,
        summary: row.summary,
        body: row.body,
        keywords: row.keywords,
        anchors: anchors(row.anchors),
        author: wire_author(row.author).into(),
        verified: row.verified,
        validity: wire_validity(row.validity).into(),
        invalid_reason: row.invalid_reason,
        superseded_by: row.superseded_by,
        session_id: value.session_id,
        ..Default::default()
    };
    *out.provenance.get_or_insert_default() = provenance(row.provenance);
    let written = out.written_at.get_or_insert_default();
    (written.seconds, written.nanos) = stamp(row.updated_at);
    out
}

pub(super) fn found(value: SearchResult) -> pb::MemorySearchResult {
    pb::MemorySearchResult {
        id: value.id,
        label: value.label,
        kind: wire_kind(value.kind).into(),
        summary: value.summary,
        snippet: value.snippet,
        author: wire_author(value.author).into(),
        verified: value.verified,
        freshness: wire_freshness(value.freshness).into(),
        revision: value.revision,
        approximate: value.approximate,
        score: value.score,
        ..Default::default()
    }
}

pub(super) fn item(value: &PreviewItem) -> pb::MemoryImportPreviewItem {
    let mut out = pb::MemoryImportPreviewItem {
        item_id: value.item_id.clone(),
        entry_id: value.entry_id.clone(),
        label: value.label.clone(),
        item_class: wire_class(value.class).into(),
        default_choice: wire_choice(value.default_choice).into(),
        reject_reason: value.reject_reason.clone(),
        ..Default::default()
    };
    if let Some(local) = &value.local {
        *out.local.get_or_insert_default() = entry(local.clone());
    }
    if let Some(imported) = &value.imported {
        *out.imported.get_or_insert_default() = entry(imported.clone());
    }
    out
}
