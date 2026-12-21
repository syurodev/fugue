package hostapi

import (
	"context"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
)

// TranscriptItemDetail is the typed body of an opened row (FUG-547). The request carries ids and one flag only.
func (h *transcriptHandler) TranscriptItemDetail(ctx context.Context, req *connect.Request[transcriptv1.TranscriptItemDetailRequest]) (*connect.Response[transcriptv1.TranscriptItemDetailResponse], error) {
	svc, principal, err := h.auth(ctx)
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, transcriptUnaryLimit)
	defer cancel()
	result, err := svc.TranscriptItemDetailFor(ctx, principal, req.Msg.SessionId, req.Msg.ItemId, req.Msg.Full)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(protoItemDetail(&result)), nil
}

func protoItemDetail(result *app.TranscriptItemDetailResult) *transcriptv1.TranscriptItemDetailResponse {
	detail := &result.Detail
	out := &transcriptv1.TranscriptItemDetailResponse{
		ItemId: result.ID, Revision: result.Revision, ContentLocked: detail.Locked, LockedNote: detail.LockedNote,
		Title: detail.Title, Reason: detail.Reason,
		Labels: &transcriptv1.TranscriptDetailLabels{Copy: detail.Labels.Copy, Copied: detail.Labels.Copied, Wrap: detail.Labels.Wrap},
	}
	if detail.Locked {
		out.Labels = nil
		return out
	}
	if detail.Cut != nil {
		out.Cut = &transcriptv1.TranscriptDetailCut{OmittedBytes: detail.Cut.OmittedBytes, Note: detail.Cut.Note, ShowFullLabel: detail.Cut.ShowFullLabel}
	}
	if detail.Input != nil {
		out.Input = protoDetailText(detail.Input)
	}
	setDetailBody(out, detail)
	return out
}

func protoDetailText(text *app.TranscriptDetailText) *transcriptv1.TranscriptDetailText {
	return &transcriptv1.TranscriptDetailText{Label: text.Label, Text: text.Text}
}

// setDetailBody sets the one body the detail has.
func setDetailBody(out *transcriptv1.TranscriptItemDetailResponse, detail *app.TranscriptDetailBody) {
	switch {
	case detail.Diff != nil:
		out.Body = &transcriptv1.TranscriptItemDetailResponse_Diff{Diff: protoDiffBody(detail.Diff)}
	case detail.Terminal != nil:
		out.Body = &transcriptv1.TranscriptItemDetailResponse_Terminal{Terminal: protoTerminalBody(detail.Terminal)}
	case detail.Entries != nil:
		out.Body = &transcriptv1.TranscriptItemDetailResponse_Entries{Entries: protoEntriesBody(detail.Entries)}
	case detail.Report != nil:
		out.Body = &transcriptv1.TranscriptItemDetailResponse_Report{Report: protoDetailText(detail.Report)}
	case detail.Fetched != nil:
		out.Body = &transcriptv1.TranscriptItemDetailResponse_Fetched{Fetched: &transcriptv1.TranscriptFetchedBody{Url: detail.Fetched.URL, Output: detail.Fetched.Output}}
	case detail.JSON != nil:
		out.Body = &transcriptv1.TranscriptItemDetailResponse_Json{Json: protoDetailText(detail.JSON)}
	case detail.Table != nil:
		out.Body = &transcriptv1.TranscriptItemDetailResponse_Table{Table: protoTableBody(detail.Table)}
	case detail.Jira != nil:
		out.Body = &transcriptv1.TranscriptItemDetailResponse_Jira{Jira: &transcriptv1.TranscriptJiraBody{
			Key: detail.Jira.Key, Title: detail.Jira.Title, StatusName: detail.Jira.StatusName,
			StatusCategory: detail.Jira.StatusCategory, ReadAtUnixMillis: detail.Jira.ReadAtUnixMillis,
		}}
	case detail.McpError != nil:
		out.Body = &transcriptv1.TranscriptItemDetailResponse_McpError{McpError: protoMcpErrorBody(detail.McpError)}
	case detail.Text != nil:
		out.Body = &transcriptv1.TranscriptItemDetailResponse_Text{Text: protoDetailText(detail.Text)}
	}
}
