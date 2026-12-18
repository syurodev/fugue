package app

// The subagent side of the rows projection: the runs of a session and the transcript of one run.

import (
	"context"
	"fmt"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// subagentItems reads the subagent items of the session and the items nested under them, oldest first. The
// scan reads metadata only; the views of the few items it keeps are rendered afterwards.
func (t *Transcripts) subagentItems(ctx context.Context, session string) ([]transcript.RowItem, error) {
	var kept []vendorstore.StoredItem
	before, scanned := int64(0), 0
	for scanned < subagentScanCap {
		older, err := t.deps.Store.Transcript(ctx, session, before, 1000)
		if err != nil {
			return nil, fmt.Errorf("scan the transcript for subagents: %w", err)
		}
		if len(older) == 0 {
			break
		}
		scanned += len(older)
		before = older[0].Sequence
		var keep []vendorstore.StoredItem
		for i := range older {
			if older[i].Kind == string(transcript.Subagent) || older[i].Metadata.TaskID != "" {
				keep = append(keep, older[i])
			}
		}
		kept = append(keep, kept...)
	}
	return t.rowItems(ctx, session, kept)
}

// TranscriptSubagentsFor reads the subagent runs of a session. fallback is how many background runs the
// client knows of from elsewhere; the header summary counts at least that many.
func (t *Transcripts) TranscriptSubagentsFor(ctx context.Context, principal, session string, fallback int64) (TranscriptSubagents, error) {
	if !IsLocalPrincipal(principal) {
		return TranscriptSubagents{}, errcode.New(errcode.PermissionDenied, "only local principals may read transcripts")
	}
	if _, err := t.deps.Store.Snapshot(ctx, session); err != nil {
		return TranscriptSubagents{}, transcriptSessionError(err)
	}
	items, err := t.subagentItems(ctx, session)
	if err != nil {
		return TranscriptSubagents{}, err
	}
	return transcript.ExtractSubagents(items, fallback), nil
}

// TranscriptSubagentRowsFor reads the Transcript view of one subagent run.
func (t *Transcripts) TranscriptSubagentRowsFor(ctx context.Context, principal, session, run string) (TranscriptRowsResult, error) {
	view, err := t.TranscriptSubagentsFor(ctx, principal, session, 0)
	if err != nil {
		return TranscriptRowsResult{}, err
	}
	projection, ok := view.SubagentTranscript(run)
	if !ok {
		return TranscriptRowsResult{}, errcode.New(errcode.TranscriptItemNotFound, "the subagent run does not exist in this session")
	}
	return rowsResult(&projection), nil
}

// knownParents maps the ids and task ids of the session's newest subagent items to the item's id, so a
// child inside the window whose parent lies outside it is recognised as a child. It is empty, with no read,
// when no item of the window carries a task id.
func (t *Transcripts) knownParents(ctx context.Context, session string, window []transcript.RowItem) (map[string]string, error) {
	nested := false
	for i := range window {
		nested = nested || window[i].Meta.TaskID != ""
	}
	if !nested {
		return map[string]string{}, nil
	}
	runs, err := t.deps.Store.SubagentItems(ctx, session, knownParentsCap)
	if err != nil {
		return nil, fmt.Errorf("read the subagent items: %w", err)
	}
	parents := make(map[string]string, 2*len(runs))
	for i := range runs {
		parents[runs[i].ID] = runs[i].ID
		if _, taken := parents[runs[i].Metadata.TaskID]; runs[i].Metadata.TaskID != "" && !taken {
			parents[runs[i].Metadata.TaskID] = runs[i].ID
		}
	}
	return parents, nil
}
