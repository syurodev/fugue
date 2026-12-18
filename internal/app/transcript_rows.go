package app

// The row projection of the transcript (GPUI G.1, FUG-394): rows, groups, folds and the subagent view as the
// host decides them, so a client draws and never classifies. The rules live in internal/transcript; this file
// reads turn-aligned windows of the store, builds the projection's input from the redacted views and hands the
// result to hostapi. Owner: application layer. Allowed callers: hostapi and application tests.

import (
	"context"
	"fmt"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// Aliases of the projection types, so hostapi maps them without importing the domain package.
type (
	// TranscriptRow is one top-level row of the projection.
	TranscriptRow = transcript.Row
	// TranscriptRowSpec is how one item reads as a row.
	TranscriptRowSpec = transcript.RowSpec
	// TranscriptSubagentRun is one subagent run.
	TranscriptSubagentRun = transcript.SubagentRun
	// TranscriptTurnDiff is a turn's file diff as a quiet row.
	TranscriptTurnDiff = transcript.TurnDiffSummary
	// TranscriptSubagents is the subagent runs of a session and their header summary.
	TranscriptSubagents = transcript.SubagentsView
)

const (
	// rowsChunk is how many stored items one window read asks for.
	rowsChunk = 200
	// rowsWindowCap bounds a window that must grow to whole turns.
	rowsWindowCap = 3000
	// subagentScanCap bounds the metadata scan of a session for its subagents.
	subagentScanCap = 20000
)

// TranscriptRowsParams are the rows request's domain fields.
type TranscriptRowsParams struct {
	Session string
	Before  int64
	Limit   int
	// From, when above zero, asks for every row from the turn that holds this sequence to the end.
	From uint64
}

// TranscriptRowItem is the presentation of one item at one revision.
type TranscriptRowItem struct {
	ID                 string
	Sequence, Revision uint64
	Spec               transcript.RowSpec
}

// TranscriptRowsResult is the rows of one window, oldest first.
type TranscriptRowsResult struct {
	Rows       []transcript.Row
	Items      []TranscriptRowItem
	HasMore    bool
	NextBefore int64
	Sequence   uint64
}

// TranscriptRows projects one turn-aligned window of the session.
func (t *Transcripts) TranscriptRows(ctx context.Context, p TranscriptRowsParams) (TranscriptRowsResult, error) {
	if p.Before < 0 || p.Limit < 0 {
		return TranscriptRowsResult{}, errcode.New(errcode.InvalidArgument, "transcript rows cursor and limit must not be negative")
	}
	session, err := t.deps.Store.Snapshot(ctx, p.Session)
	if err != nil {
		return TranscriptRowsResult{}, transcriptSessionError(err)
	}
	stored, hasMore, err := t.rowsWindow(ctx, &p)
	if err != nil {
		return TranscriptRowsResult{}, err
	}
	items, err := t.rowItems(ctx, p.Session, stored)
	if err != nil {
		return TranscriptRowsResult{}, err
	}
	projection := transcript.Project(items, transcript.ProjectOptions{Vendor: session.Vendor, Running: sessionWorking(session.State)})
	result := rowsResult(&projection)
	result.HasMore = hasMore
	if hasMore && len(stored) > 0 {
		result.NextBefore = stored[0].Sequence
	}
	result.Sequence, err = storeRevision(session.LastSequence)
	if err != nil {
		return TranscriptRowsResult{}, err
	}
	return result, nil
}

// TranscriptRowsFor applies the Host API principal check before reading.
func (t *Transcripts) TranscriptRowsFor(ctx context.Context, principal string, p TranscriptRowsParams) (TranscriptRowsResult, error) {
	if !IsLocalPrincipal(principal) {
		return TranscriptRowsResult{}, errcode.New(errcode.PermissionDenied, "only local principals may read transcripts")
	}
	return t.TranscriptRows(ctx, p)
}

// sessionWorking is true while the session works on a turn, so its newest turn has no footer yet.
func sessionWorking(state string) bool {
	return state == vendorstore.StateRunning || state == vendorstore.StateAwaitingApproval
}

func rowsResult(projection *transcript.Projection) TranscriptRowsResult {
	result := TranscriptRowsResult{Rows: projection.Rows}
	for _, ref := range projection.Order {
		result.Items = append(result.Items, TranscriptRowItem{ID: ref.ID, Sequence: ref.Sequence, Revision: ref.Revision, Spec: projection.Specs[ref.ID]})
	}
	return result
}

// rowsWindow reads the newest window that satisfies the request and grows it to whole turns, so a group, a
// fold and a footer are never cut. It returns the items oldest first and whether older ones remain.
func (t *Transcripts) rowsWindow(ctx context.Context, p *TranscriptRowsParams) ([]vendorstore.StoredItem, bool, error) {
	limit := p.Limit
	if limit <= 0 {
		limit = defaultPageLimit
	}
	limit = min(limit, 500)
	before := p.Before
	if p.From > 0 {
		before = 0
	}
	var window []vendorstore.StoredItem
	for len(window) < rowsWindowCap {
		size := rowsChunk
		if p.From == 0 && len(window) < limit {
			size = limit - len(window)
		}
		older, err := t.deps.Store.Transcript(ctx, p.Session, before, size)
		if err != nil {
			return nil, false, fmt.Errorf("read the transcript window: %w", err)
		}
		if len(older) == 0 {
			return window, false, nil
		}
		window = append(older, window...)
		before = window[0].Sequence
		if start, ok := alignedStart(window, limit, p.From); ok && start > 0 {
			return window[start:], true, nil
		}
	}
	return window, true, nil
}

// alignedStart is where the window starts once it satisfies the request and begins at the start of a turn:
// the newest limit items, or every item from the sequence from, grown older to the turn boundary. ok is
// false while the window is still short of that.
func alignedStart(window []vendorstore.StoredItem, limit int, from uint64) (int, bool) {
	start := -1
	for i := len(window) - 1; i >= 0 && start < 0; i-- {
		if from > 0 && uint64(max(window[i].Sequence, 0)) <= from || from == 0 && len(window)-i >= limit {
			start = i
		}
	}
	if start < 0 {
		return 0, false
	}
	for start > 0 && window[start-1].TurnID == window[start].TurnID {
		start--
	}
	return start, true
}

// rowItems builds the projection input of stored items, oldest first.
func (t *Transcripts) rowItems(ctx context.Context, session string, stored []vendorstore.StoredItem) ([]transcript.RowItem, error) {
	locked := !t.unlocked()
	live := t.streamingTexts(session, locked)
	items := make([]transcript.RowItem, 0, len(stored))
	for i := range stored {
		entry, err := t.entryWithView(ctx, session, &stored[i], locked)
		if err != nil {
			return nil, err
		}
		item := rowItemOf(&entry)
		if text, streaming := live[entry.ID]; streaming {
			item.Streaming = true
			item.View.Text = text
		}
		items = append(items, item)
	}
	return items, nil
}

// streamingTexts is the latest delta text per item the host holds in memory. While the vault is locked
// no delta flows and there is none.
func (t *Transcripts) streamingTexts(session string, locked bool) map[string]string {
	out := map[string]string{}
	if locked {
		return out
	}
	t.mu.Lock()
	st := t.sessions[session]
	t.mu.Unlock()
	if st == nil {
		return out
	}
	st.mu.Lock()
	defer st.mu.Unlock()
	for id, view := range st.views {
		out[id] = view.Text
	}
	return out
}

func rowItemOf(entry *TranscriptEntry) transcript.RowItem {
	view := &entry.View
	rowView := transcript.RowView{
		Text: view.Text, Title: view.Title, Input: view.Input, Link: view.Link, Files: view.Files, ExitCode: view.ExitCode,
	}
	if view.Hook != nil {
		rowView.Hook = &transcript.RowHook{
			Name: view.Hook.Name, Event: view.Hook.Event, Outcome: view.Hook.Outcome,
			ExitCode: view.Hook.ExitCode, Answered: view.Hook.Answered,
		}
	}
	return transcript.RowItem{
		ID: entry.ID, TurnID: entry.TurnID, Kind: entry.Kind, Sequence: entry.Sequence, Revision: entry.Revision,
		CreatedAt: transcript.ParseRowTime(entry.CreatedAt), UpdatedAt: transcript.ParseRowTime(entry.UpdatedAt),
		Locked: entry.ContentLocked, Meta: rowMetaOf(&entry.Metadata), View: rowView,
	}
}

func rowMetaOf(m *vendorstore.ItemMetadata) transcript.RowMeta {
	return transcript.RowMeta{
		Tool: m.Tool, Status: m.Status, ChangeKind: m.ChangeKind, RequestKind: m.RequestKind, Decision: m.Decision,
		Code: m.Code, Level: m.Level, ReasoningState: m.ReasoningState, TaskID: m.TaskID, Model: m.Model,
		ExitCode: m.ExitCode, DurationMillis: m.DurationMillis, LinesAdded: m.LinesAdded, LinesRemoved: m.LinesRemoved,
		StepCount: m.StepCount, InputTokens: m.InputTokens, OutputTokens: m.OutputTokens,
		FilesAdded: m.FilesAdded, FilesModified: m.FilesModified, FilesDeleted: m.FilesDeleted, FilesRenamed: m.FilesRenamed,
		Background: m.Background, Overlapped: m.Overlapped,
	}
}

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

// TranscriptSubagentsFor reads the subagent runs of a session.
func (t *Transcripts) TranscriptSubagentsFor(ctx context.Context, principal, session string) (TranscriptSubagents, error) {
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
	return transcript.ExtractSubagents(items), nil
}

// TranscriptSubagentRowsFor reads the Transcript view of one subagent run.
func (t *Transcripts) TranscriptSubagentRowsFor(ctx context.Context, principal, session, run string) (TranscriptRowsResult, error) {
	view, err := t.TranscriptSubagentsFor(ctx, principal, session)
	if err != nil {
		return TranscriptRowsResult{}, err
	}
	projection, ok := view.SubagentTranscript(run)
	if !ok {
		return TranscriptRowsResult{}, errcode.New(errcode.TranscriptItemNotFound, "the subagent run does not exist in this session")
	}
	return rowsResult(&projection), nil
}
