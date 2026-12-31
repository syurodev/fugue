//! The row projection, from stored items to the wire: the port of `transcript_rows_handler.go` and `transcript_annotations.go`.
//! ADR 0010: the projection can rebuild a secret that the stored text wrote with JSON escapes, so
//! every string it returns is masked again here. Ids and keys are not text.

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::transcript::v1 as pb;
use fugue_proto::generated::fugue::transcript::v1::__buffa::oneof::transcript_row_spec::Detail as Wire;
use fugue_transcript::{parse_row_time, Kind, MessageText, Row, RowDetail, RowHook, RowItem, RowMeta, RowSpec, RowView, TextAnnotations};
use fugue_vendorstore::{ItemMetadata, StoredItem};

use super::content::View;
use super::mask::Masker;
use super::wire::{files, u32_of, u64_of};

/// What every outgoing string goes through.
pub(super) struct Out<'a>(pub(super) &'a dyn Masker);

impl Out<'_> {
    pub(super) fn text(&self, text: &str) -> String {
        self.0.again(text).into_owned()
    }
}

fn row_meta(m: &ItemMetadata) -> RowMeta {
    macro_rules! copied {
        ($($field:ident),*) => {
            RowMeta { $($field: m.$field.clone(),)* }
        };
    }
    copied!(
        tool,
        status,
        change_kind,
        request_kind,
        decision,
        code,
        level,
        reasoning_state,
        task_id,
        model,
        resumes,
        report_sent,
        exit_code,
        duration_millis,
        lines_added,
        lines_removed,
        step_count,
        input_tokens,
        output_tokens,
        files_added,
        files_modified,
        files_deleted,
        files_renamed,
        background,
        overlapped,
        origin,
        worker_id,
        current_step
    )
}

pub(super) fn row_view(view: View) -> RowView {
    RowView {
        text: view.text,
        title: view.title,
        input: view.input,
        prompt: view.prompt,
        link: view.link,
        files: view.files,
        steps: view.steps,
        hook: view.hook.map(|h| RowHook { name: h.name, event: h.event, outcome: h.outcome, exit_code: h.exit_code, answered: h.answered }),
        exit_code: view.exit_code,
        truncated: view.truncated,
        omitted_bytes: i64::try_from(view.omitted_bytes).unwrap_or(i64::MAX),
        attachments: view.attachments,
    }
}

/// A stored item as the projection reads it.
pub(super) fn row_item(item: &StoredItem, view: Option<View>, locked: bool) -> Result<RowItem, Error> {
    let number = |value: i64| u64::try_from(value).map_err(|_| Error::new(Code::Internal, "negative vendor sequence"));
    Ok(RowItem {
        id: item.id.clone(),
        turn_id: item.turn_id.clone(),
        turn_origin: item.turn_origin.clone(),
        kind: Kind::parse(&item.kind),
        sequence: number(item.sequence)?,
        revision: number(item.revision)?,
        created_at: parse_row_time(&item.created_at),
        updated_at: parse_row_time(&item.updated_at),
        streaming: false,
        locked,
        meta: row_meta(&item.metadata),
        view: row_view(view.unwrap_or_default()),
    })
}

pub(super) fn record(out: &Out<'_>, row: &Row) -> pb::TranscriptRowRecord {
    let mut record = pb::TranscriptRowRecord {
        key: row.key.clone(),
        r#type: row.row_type.to_owned(),
        item_id: row.item_id.clone(),
        footer: out.text(&row.footer),
        text: out.text(&row.text),
        label: out.text(&row.label),
        active: row.active,
        current_turn: row.current_turn,
        preamble: row.preamble,
        unanswered: row.unanswered,
        ..Default::default()
    };
    if let Some(group) = &row.group {
        let entry = |e: &fugue_transcript::GroupEntry| pb::TranscriptGroupEntry {
            key: e.key.clone(),
            summary: e.summary,
            item_id: e.item_id.clone(),
            child_item_ids: e.children.clone(),
            verb: e.verb.to_owned(),
            label: out.text(&e.label),
            item_ids: e.item_ids.clone(),
            nested_label: out.text(&e.nested_label),
            nested_open_by_default: e.nested_open_by_default,
            ..Default::default()
        };
        record.group = pb::TranscriptWorkGroup {
            item_ids: group.item_ids.clone(),
            header: out.text(&group.header),
            running: group.running,
            failed: group.failed,
            duration_millis: group.duration_millis,
            entries: group.entries.iter().map(entry).collect(),
            open_by_default: group.open_by_default,
            failed_label: out.text(&group.failed_label),
            ..Default::default()
        }
        .into();
    }
    record
}

fn annotations(out: &Out<'_>, found: &TextAnnotations) -> pb::TranscriptTextAnnotations {
    let links = found.links.iter().map(|link| pb::TranscriptLinkAnnotation {
        url: out.text(&link.url),
        kind: link.kind.to_owned(),
        openable: link.openable,
        public_https: link.public_https,
        badge_kind: link.badge_kind.to_owned(),
        badge_label: out.text(&link.badge_label),
        ..Default::default()
    });
    let images = found.images.iter().map(|image| pb::TranscriptImageAnnotation {
        src: out.text(&image.src),
        kind: image.kind.to_owned(),
        allowed: image.allowed,
        local_path: out.text(&image.local_path),
        fallback_label: out.text(&image.fallback_label),
        fallback_tooltip: image.fallback_tooltip.to_owned(),
        load_label: out.text(&image.load_label),
        load_tooltip: out.text(&image.load_tooltip),
        ..Default::default()
    });
    let file_refs = found.file_refs.iter().map(|found| pb::TranscriptFileRefAnnotation {
        kind: found.kind.to_owned(),
        start: u32_of(found.start),
        end: u32_of(found.end),
        text: out.text(&found.text),
        path: out.text(&found.file.path),
        line: u64_of(found.file.line),
        line_end: u64_of(found.file.line_end),
        folder: found.file.folder,
        ..Default::default()
    });
    pb::TranscriptTextAnnotations {
        links: links.collect(),
        images: images.collect(),
        file_refs: file_refs.collect(),
        truncated: found.truncated,
        ..Default::default()
    }
}

fn detail(out: &Out<'_>, detail: &RowDetail) -> Option<Wire> {
    macro_rules! boxed {
        ($variant:ident, $message:ident { $($field:ident: $value:expr),* $(,)? }) => {
            Some(Wire::$variant(Box::new(pb::$message { $($field: $value,)* ..Default::default() })))
        };
    }
    if let Some(h) = &detail.hook {
        return boxed!(
            Hook,
            TranscriptHookRow {
                name: out.text(&h.name),
                event: out.text(&h.event),
                outcome: h.outcome.to_owned(),
                exit_code: out.text(&h.exit_code),
                mark: h.mark.to_owned(),
                mark_label: h.mark_label.to_owned(),
                failure: out.text(&h.failure),
                detail: out.text(&h.detail),
                output: out.text(&h.output),
                title: out.text(&h.title),
            }
        );
    }
    if let Some(r) = &detail.report {
        return boxed!(
            Report,
            TranscriptSubagentReportRow {
                title: r.title.to_owned(),
                sender: out.text(&r.sender),
                run_id: r.run_id.clone(),
                open_label: r.open_label.to_owned(),
                locked: r.locked,
                locked_label: r.locked_label.to_owned(),
            }
        );
    }
    if let Some(c) = &detail.compacted {
        return boxed!(
            Compacted,
            TranscriptCompactedRow {
                phase: c.phase.to_owned(),
                title: out.text(&c.title),
                body: out.text(&c.body),
                label: out.text(&c.label),
                started_unix_millis: c.started_unix_millis,
                updated_unix_millis: c.updated_unix_millis,
            }
        );
    }
    if let Some(v) = &detail.vendor_exit {
        return boxed!(
            VendorExit,
            TranscriptVendorExitRow {
                title: out.text(&v.title),
                tail: out.text(&v.tail),
                locked: v.locked,
                locked_label: v.locked_label.to_owned(),
            }
        );
    }
    if let Some(c) = &detail.code_change {
        return boxed!(
            CodeChange,
            TranscriptCodeChangeRow { text: out.text(&c.text), link: out.text(&c.link), open_label: c.open_label.to_owned() }
        );
    }
    if let Some(d) = &detail.turn_diff {
        let mut shown = files(&d.files);
        shown.iter_mut().for_each(|file| file.header = out.text(&file.header));
        return boxed!(
            TurnDiff,
            TranscriptTurnDiffRow {
                label: out.text(&d.label),
                changed_files: d.changed_files,
                files: shown,
                partial: d.partial,
                overlapped: d.overlapped,
                partial_label: d.partial_label.to_owned(),
                overlapped_label: d.overlapped_label.to_owned(),
                files_note: d.files_note.to_owned(),
            }
        );
    }
    if let Some(p) = &detail.plan {
        let steps = p.steps.iter().map(|step| pb::TranscriptPlanStep {
            text: out.text(&step.text),
            state: step.state.to_owned(),
            state_label: step.state_label.to_owned(),
            ..Default::default()
        });
        return boxed!(
            Plan,
            TranscriptPlanRow {
                title: p.title.to_owned(),
                steps: steps.collect(),
                omitted: p.omitted,
                note: out.text(&p.note),
                locked: p.locked,
                locked_label: p.locked_label.to_owned(),
            }
        );
    }
    if let Some(n) = &detail.notice {
        return boxed!(
            Notice,
            TranscriptNoticeRow {
                level: n.level.to_owned(),
                text: out.text(&n.text),
                count: n.count,
                count_label: out.text(&n.count_label),
                stop: n.stop,
                stop_label: n.stop_label.to_owned(),
                locked: n.locked,
                locked_label: n.locked_label.to_owned(),
            }
        );
    }
    let r = detail.reasoning.as_ref()?;
    boxed!(
        Reasoning,
        TranscriptReasoningRow { label: out.text(&r.label), opens: r.opens, redacted: r.redacted, open_by_default: r.open_by_default }
    )
}

fn spec(out: &Out<'_>, spec: &RowSpec) -> pb::TranscriptRowSpec {
    let chips = spec.chips.iter().map(|chip| pb::TranscriptRowChip {
        kind: chip.kind.to_owned(),
        label: out.text(&chip.label),
        tooltip: out.text(&chip.tooltip),
        ..Default::default()
    });
    let attachments = spec.attachments.iter().enumerate().map(|(index, file)| pb::TranscriptMessageAttachment {
        index: u32_of(index),
        name: out.text(&file.name),
        kind: file.kind.clone(),
        size_label: file.size_label.clone(),
        readable: file.readable,
        path: out.text(&file.path),
        ..Default::default()
    });
    pb::TranscriptRowSpec {
        attachments: attachments.collect(),
        verb: spec.verb.to_owned(),
        label: out.text(&spec.label),
        path: out.text(&spec.path),
        lines: out.text(&spec.lines),
        query: out.text(&spec.query),
        dir: out.text(&spec.dir),
        command: out.text(&spec.command),
        url: out.text(&spec.url),
        tool: out.text(&spec.tool),
        added: spec.added,
        removed: spec.removed,
        warning: spec.warning,
        action: spec.action.to_owned(),
        object: out.text(&spec.object),
        result: out.text(&spec.result),
        result_danger: spec.result_danger,
        running: spec.running,
        opens: spec.opens,
        status_line: out.text(&spec.status_line),
        tally: spec.tally,
        hidden: spec.hidden,
        detail: detail(out, &spec.detail),
        annotations: spec.annotations.as_ref().map_or_else(Default::default, |found| annotations(out, found).into()),
        detail_loading_label: spec.detail_loading.to_owned(),
        detail_failed_label: spec.detail_failed.to_owned(),
        origin_label: spec.origin_label.to_owned(),
        chips: chips.collect(),
        task_id: spec.task_id.clone(),
        can_stop: spec.can_stop,
        can_background: spec.can_background,
        resumed_run_id: spec.resumed_run_id.clone(),
        ..Default::default()
    }
}

fn message(out: &Out<'_>, m: &MessageText) -> pb::TranscriptMessageText {
    pb::TranscriptMessageText {
        text: out.text(&m.text),
        truncated: m.truncated,
        omitted_bytes: m.omitted_bytes,
        text_deferred: m.text_deferred,
        locked: m.locked,
        streaming: m.streaming,
        note: m.note.to_owned(),
        show_more_label: m.show_more_label.to_owned(),
        placeholder: m.placeholder.to_owned(),
        time_label: m.time_label.clone(),
        time_full: m.time_full.clone(),
        copy_label: m.copy_label.to_owned(),
        copied_label: m.copied_label.to_owned(),
        ..Default::default()
    }
}

pub(super) fn item(
    out: &Out<'_>,
    at: &fugue_transcript::ItemRef,
    row: Option<&RowSpec>,
    text: Option<&MessageText>,
) -> pb::TranscriptRowItem {
    let mut spec = spec(out, &row.cloned().unwrap_or_default());
    let message = text.map(|text| message(out, text));
    // File references are byte ranges of the message text: none survive a text the mask changed.
    if message.as_ref().zip(text).is_some_and(|(sent, text)| sent.text != text.text) {
        if let Some(found) = spec.annotations.as_option_mut() {
            found.file_refs.clear();
        }
    }
    pb::TranscriptRowItem {
        item_id: at.id.clone(),
        revision: at.revision,
        sequence: at.sequence,
        spec: spec.into(),
        message: message.map_or_else(Default::default, Into::into),
        ..Default::default()
    }
}
