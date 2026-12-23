package hostapi

import (
	"context"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
)

// transcriptRowsLimitCap bounds the items one rows page asks for, on the lead's rows and on a run's alike.
const transcriptRowsLimitCap = 500

func (h *transcriptHandler) TranscriptRows(ctx context.Context, req *connect.Request[transcriptv1.TranscriptRowsRequest]) (*connect.Response[transcriptv1.TranscriptRowsResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, transcriptUnaryLimit)
	defer cancel()
	limit := min(req.Msg.Limit, transcriptRowsLimitCap)
	result, err := svc.TranscriptRowsFor(ctx, principal, app.TranscriptRowsParams{
		Session: req.Msg.SessionId, Before: req.Msg.BeforeSequence, Limit: int(limit), From: req.Msg.FromSequence,
		TurnOfSequence: req.Msg.TurnOfSequence,
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(protoTranscriptRows(&result)), nil
}

func (h *transcriptHandler) TranscriptSubagents(ctx context.Context, req *connect.Request[transcriptv1.TranscriptSubagentsRequest]) (*connect.Response[transcriptv1.TranscriptSubagentsResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, transcriptUnaryLimit)
	defer cancel()
	view, err := svc.TranscriptSubagentsFor(ctx, principal, req.Msg.SessionId, max(req.Msg.BackgroundFallbackCount, 0))
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &transcriptv1.TranscriptSubagentsResponse{
		Total: view.Total, ActiveCount: view.ActiveCount, FailedCount: view.Failed, Headline: view.Headline,
		Tooltip: view.Tooltip, AriaLabel: view.AriaLabel, Overflow: view.Overflow, OverflowLabel: view.OverflowLabel,
		Wording: protoSubagentWording(),
	}
	for i := range view.Runs {
		out.Runs = append(out.Runs, protoSubagentRun(&view.Runs[i]))
	}
	return connect.NewResponse(out), nil
}

func (h *transcriptHandler) TranscriptSubagentRows(ctx context.Context, req *connect.Request[transcriptv1.TranscriptSubagentRowsRequest]) (*connect.Response[transcriptv1.TranscriptSubagentRowsResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, transcriptUnaryLimit)
	defer cancel()
	// The cap matches TranscriptRows; 0 stays the host default, the whole run up to its own cap.
	result, err := svc.TranscriptSubagentRowsFor(ctx, principal, &app.TranscriptSubagentRowsParams{
		Session: req.Msg.SessionId, Run: req.Msg.SubagentItemId, Before: req.Msg.BeforeSequence,
		Limit: int(min(req.Msg.Limit, transcriptRowsLimitCap)),
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(protoSubagentRows(&result)), nil
}

func protoSubagentRows(result *app.TranscriptRowsResult) *transcriptv1.TranscriptSubagentRowsResponse {
	rows := protoTranscriptRows(result)
	return &transcriptv1.TranscriptSubagentRowsResponse{
		Rows: rows.Rows, Items: rows.Items, HasMore: result.HasMore, NextBeforeSequence: result.NextBefore,
		Wording: protoSubagentWording(),
	}
}

// protoSubagentWording is the host's fixed wording of the Subagents slot.
func protoSubagentWording() *transcriptv1.TranscriptSubagentWording {
	w := app.SubagentWording()
	return &transcriptv1.TranscriptSubagentWording{
		Title: w.Title, BackLabel: w.BackLabel, EmptyTitle: w.EmptyTitle, EmptyDescription: w.EmptyDescription,
		PromptLabel: w.PromptLabel, ModelPrefix: w.ModelPrefix, FinalReportLabel: w.FinalReportLabel,
		EmptyRunningTitle: w.EmptyRunningTitle, EmptyRunningDescription: w.EmptyRunningDescription,
		EmptyIdleTitle: w.EmptyIdleTitle, EmptyIdleDescription: w.EmptyIdleDescription,
		RunningLabel: w.RunningLabel, BackgroundLabel: w.BackgroundLabel, StopLabel: w.StopLabel,
		JumpToLatestLabel: w.JumpToLatestLabel,
	}
}

func protoTranscriptRows(result *app.TranscriptRowsResult) *transcriptv1.TranscriptRowsResponse {
	out := &transcriptv1.TranscriptRowsResponse{
		HasMore: result.HasMore, NextBeforeSequence: result.NextBefore, Sequence: result.Sequence,
		StartSequence: result.StartSequence, EndSequence: result.EndSequence, PartialTurn: result.PartialTurn,
	}
	for i := range result.Rows {
		out.Rows = append(out.Rows, protoRowRecord(&result.Rows[i]))
	}
	for i := range result.Items {
		item := &result.Items[i]
		out.Items = append(out.Items, &transcriptv1.TranscriptRowItem{
			ItemId: item.ID, Sequence: item.Sequence, Revision: item.Revision, Spec: protoRowSpec(&item.Spec),
			Message: protoMessageText(item.Message),
		})
	}
	return out
}

func protoRowRecord(row *app.TranscriptRow) *transcriptv1.TranscriptRowRecord {
	out := &transcriptv1.TranscriptRowRecord{
		Key: row.Key, Type: row.Type, ItemId: row.ItemID, Footer: row.Footer, Text: row.Text, Label: row.Label, Active: row.Active,
	}
	if row.Group == nil {
		return out
	}
	group := &transcriptv1.TranscriptWorkGroup{
		ItemIds: row.Group.ItemIDs, Header: row.Group.Header, Running: row.Group.Running, Failed: row.Group.Failed,
		DurationMillis: row.Group.DurationMillis, OpenByDefault: row.Group.OpenByDefault, FailedLabel: row.Group.FailedLabel,
	}
	for i := range row.Group.Entries {
		entry := &row.Group.Entries[i]
		group.Entries = append(group.Entries, &transcriptv1.TranscriptGroupEntry{
			Key: entry.Key, Summary: entry.Summary, ItemId: entry.ItemID, ChildItemIds: entry.Children,
			Verb: entry.Verb, Label: entry.Label, ItemIds: entry.ItemIDs,
			NestedLabel: entry.NestedLabel, NestedOpenByDefault: entry.NestedOpenByDefault,
		})
	}
	out.Group = group
	return out
}

func protoRowSpec(spec *app.TranscriptRowSpec) *transcriptv1.TranscriptRowSpec {
	out := &transcriptv1.TranscriptRowSpec{
		Verb: spec.Verb, Label: spec.Label, Path: spec.Path, Lines: spec.Lines, Query: spec.Query, Dir: spec.Dir,
		Command: spec.Command, Url: spec.URL, Tool: spec.Tool, Added: spec.Added, Removed: spec.Removed,
		Warning: spec.Warning, Action: spec.Action, Object: spec.Object, Result: spec.Result,
		ResultDanger: spec.ResultDanger, Running: spec.Running, Opens: spec.Opens, StatusLine: spec.StatusLine,
		Tally: spec.Tally, Hidden: spec.Hidden, Annotations: protoTextAnnotations(spec.Annotations),
		DetailLoadingLabel: spec.DetailLoading, DetailFailedLabel: spec.DetailFailed,
		OriginLabel: spec.OriginLabel, TaskId: spec.TaskID, CanStop: spec.CanStop, CanBackground: spec.CanBackground,
		ResumedRunId: spec.ResumedRunID,
	}
	for _, chip := range spec.Chips {
		out.Chips = append(out.Chips, &transcriptv1.TranscriptRowChip{Kind: chip.Kind, Label: chip.Label, Tooltip: chip.Tooltip})
	}
	switch detail := &spec.Detail; {
	case detail.Hook != nil:
		out.Detail = &transcriptv1.TranscriptRowSpec_Hook{Hook: &transcriptv1.TranscriptHookRow{
			Name: detail.Hook.Name, Event: detail.Hook.Event, Outcome: detail.Hook.Outcome, ExitCode: detail.Hook.ExitCode,
			Mark: detail.Hook.Mark, MarkLabel: detail.Hook.MarkLabel, Failure: detail.Hook.Failure,
			Detail: detail.Hook.Detail, Output: detail.Hook.Output, Title: detail.Hook.Title,
		}}
	case detail.Compacted != nil:
		out.Detail = &transcriptv1.TranscriptRowSpec_Compacted{Compacted: &transcriptv1.TranscriptCompactedRow{
			Phase: detail.Compacted.Phase, Title: detail.Compacted.Title, Body: detail.Compacted.Body, Label: detail.Compacted.Label,
			StartedUnixMillis: detail.Compacted.StartedUnixMillis, UpdatedUnixMillis: detail.Compacted.UpdatedUnixMillis,
		}}
	case detail.VendorExit != nil:
		out.Detail = &transcriptv1.TranscriptRowSpec_VendorExit{VendorExit: &transcriptv1.TranscriptVendorExitRow{
			Title: detail.VendorExit.Title, Tail: detail.VendorExit.Tail, Locked: detail.VendorExit.Locked,
			LockedLabel: detail.VendorExit.LockedLabel,
		}}
	case detail.CodeChange != nil:
		out.Detail = &transcriptv1.TranscriptRowSpec_CodeChange{CodeChange: &transcriptv1.TranscriptCodeChangeRow{
			Text: detail.CodeChange.Text, Link: detail.CodeChange.Link, OpenLabel: detail.CodeChange.OpenLabel,
		}}
	case detail.TurnDiff != nil:
		out.Detail = &transcriptv1.TranscriptRowSpec_TurnDiff{TurnDiff: protoTurnDiffRow(detail.TurnDiff)}
	case detail.Plan != nil:
		out.Detail = &transcriptv1.TranscriptRowSpec_Plan{Plan: protoPlanRow(detail.Plan)}
	case detail.Notice != nil:
		out.Detail = &transcriptv1.TranscriptRowSpec_Notice{Notice: &transcriptv1.TranscriptNoticeRow{
			Level: detail.Notice.Level, Text: detail.Notice.Text, Count: detail.Notice.Count, CountLabel: detail.Notice.CountLabel,
			Stop: detail.Notice.Stop, StopLabel: detail.Notice.StopLabel, Locked: detail.Notice.Locked,
			LockedLabel: detail.Notice.LockedLabel,
		}}
	case detail.Reasoning != nil:
		out.Detail = &transcriptv1.TranscriptRowSpec_Reasoning{Reasoning: &transcriptv1.TranscriptReasoningRow{
			Label: detail.Reasoning.Label, Opens: detail.Reasoning.Opens, Redacted: detail.Reasoning.Redacted,
			OpenByDefault: detail.Reasoning.OpenByDefault,
		}}
	}
	return out
}

func protoPlanRow(plan *app.TranscriptPlan) *transcriptv1.TranscriptPlanRow {
	out := &transcriptv1.TranscriptPlanRow{
		Title: plan.Title, Omitted: plan.Omitted, Note: plan.Note, Locked: plan.Locked, LockedLabel: plan.LockedLabel,
	}
	for _, step := range plan.Steps {
		out.Steps = append(out.Steps, &transcriptv1.TranscriptPlanStep{Text: step.Text, State: step.State, StateLabel: step.StateLabel})
	}
	return out
}

func protoSubagentRun(run *app.TranscriptSubagentRun) *transcriptv1.TranscriptSubagentRun {
	out := &transcriptv1.TranscriptSubagentRun{
		Id: run.ID, TaskId: run.TaskID, Title: run.Title, Prompt: run.Prompt, Output: run.Output, Phase: run.Phase,
		StatusLine: run.StatusLine, Danger: run.Danger, StepCount: run.StepCount, DurationMillis: run.DurationMillis,
		PhaseLabel: run.PhaseLabel, AgentLabel: run.AgentLabel, ActiveTool: run.ActiveTool, Background: run.Background, RunningStepIds: run.RunningSteps, ChildItemIds: run.ChildIDs,
		Avatar: &transcriptv1.TranscriptSubagentAvatar{
			Initial: run.Avatar.Initial, Tint: safeInt32(run.Avatar.Tint), Status: run.Avatar.Status,
		},
	}
	if run.Now != nil {
		out.Now = &transcriptv1.TranscriptNowBar{
			Mode: run.Now.Mode, Warning: run.Now.Warning, Label: run.Now.Label, Object: run.Now.Object,
			More: run.Now.More, MoreLabel: run.Now.MoreLabel, Tooltip: run.Now.Tooltip,
		}
	}
	return out
}

func protoTurnDiffRow(row *app.TranscriptTurnDiff) *transcriptv1.TranscriptTurnDiffRow {
	out := &transcriptv1.TranscriptTurnDiffRow{
		Label: row.Label, ChangedFiles: row.ChangedFiles, Partial: row.Partial, Overlapped: row.Overlapped,
		PartialLabel: row.PartialLabel, OverlappedLabel: row.OverlappedLabel, FilesNote: row.FilesNote,
	}
	for i := range row.Files {
		file := &row.Files[i]
		out.Files = append(out.Files, &transcriptv1.TranscriptFileSummary{
			Header: file.Header, Added: safeUint32(file.Added), Removed: safeUint32(file.Removed),
		})
	}
	return out
}

// protoMessageText maps the text of a message and its wording; nil stays unset.
func protoMessageText(in *app.TranscriptMessageText) *transcriptv1.TranscriptMessageText {
	if in == nil {
		return nil
	}
	return &transcriptv1.TranscriptMessageText{
		Text: in.Text, Truncated: in.Truncated, OmittedBytes: in.OmittedBytes, TextDeferred: in.TextDeferred,
		Locked: in.Locked, Streaming: in.Streaming, Note: in.Note, ShowMoreLabel: in.ShowMoreLabel, Placeholder: in.Placeholder,
		TimeLabel: in.TimeLabel, TimeFull: in.TimeFull, CopyLabel: in.CopyLabel, CopiedLabel: in.CopiedLabel,
	}
}
