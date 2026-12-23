package app

// The row projection of the transcript (GPUI G.1, FUG-394): rows, groups, folds and the subagent view as the
// host decides them, so a client draws and never classifies. The rules live in internal/transcript; this file
// reads turn-aligned windows of the store, builds the projection's input from the redacted views and hands the
// result to hostapi. Owner: application layer. Allowed callers: hostapi and application tests.

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// Aliases of the projection types, so hostapi maps them without importing the domain package.
type (
	// TranscriptRow is one top-level row of the projection.
	TranscriptRow = transcript.Row
	// TranscriptRowGroup is one "Worked for ..." group of a work row.
	TranscriptRowGroup = transcript.Group
	// TranscriptRowGroupEntry is one line of a group.
	TranscriptRowGroupEntry = transcript.GroupEntry
	// TranscriptRowSpec is how one item reads as a row.
	TranscriptRowSpec = transcript.RowSpec
	// TranscriptTextAnnotations is what the host read in the text of one message: links, images, file references.
	TranscriptTextAnnotations = transcript.TextAnnotations
	// TranscriptLinkAnnotation is the verdict on one link target of a message.
	TranscriptLinkAnnotation = transcript.LinkAnnotation
	// TranscriptImageAnnotation is the verdict on one image source of a message.
	TranscriptImageAnnotation = transcript.ImageAnnotation
	// TranscriptFileRefAnnotation is a file named in the text of a message.
	TranscriptFileRefAnnotation = transcript.FileRefAnnotation
	// TranscriptMessageText is the bounded text of one message and its wording.
	TranscriptMessageText = transcript.MessageText
	// TranscriptSubagentRun is one subagent run.
	TranscriptSubagentRun = transcript.SubagentRun
	// TranscriptTurnDiff is a turn's file diff as a quiet row.
	TranscriptTurnDiff = transcript.TurnDiffSummary
	// TranscriptPlan is a plan as a row.
	TranscriptPlan = transcript.PlanSummary
	// TranscriptSubagentWording is the host's fixed wording of the Subagents slot.
	TranscriptSubagentWording = transcript.SubagentWording
	// TranscriptSubagents is the subagent runs of a session and their header summary.
	TranscriptSubagents = transcript.SubagentsView
)

const (
	// rowsChunk is how many stored items one window read asks for.
	rowsChunk = 200
	// rowsWindowCap bounds the items one response decodes and projects. A turn longer than this is cut and
	// the response says so (partial_turn).
	rowsWindowCap = 3000
	// subagentRelatedCap bounds the items one subagents read keeps: the runs of a session and their children.
	// It counts only those items, not the session, so a long session does not lose its older runs to it.
	subagentRelatedCap = 20000
)

// SubagentWording is the host's fixed wording of the Subagents slot and of a run's transcript.
func SubagentWording() TranscriptSubagentWording { return transcript.DefaultSubagentWording() }

// TranscriptRowsParams are the rows request's domain fields.
type TranscriptRowsParams struct {
	Session string
	Before  int64
	Limit   int
	// From, when above zero, asks for every row from the turn that holds this sequence to the end.
	From uint64
	// TurnOfSequence, when above zero, asks for the rows of only the turn that holds this item sequence.
	TurnOfSequence uint64
}

// TranscriptRowItem is the presentation of one item at one revision.
type TranscriptRowItem struct {
	ID                 string
	Sequence, Revision uint64
	Spec               transcript.RowSpec
	// Message is the text of a user or assistant message and its wording; nil on every other item.
	Message *transcript.MessageText
}

// TranscriptRowsResult is the rows of one window, oldest first.
type TranscriptRowsResult struct {
	Rows       []transcript.Row
	Items      []TranscriptRowItem
	HasMore    bool
	NextBefore int64
	Sequence   uint64
	// StartSequence is the sequence of the window's first item: the start of a turn, or of the cut when
	// PartialTurn. EndSequence is the last one. Both are zero when the window holds no stored item.
	StartSequence, EndSequence uint64
	PartialTurn                bool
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
	read, err := t.readRows(ctx, &p)
	if err != nil {
		return TranscriptRowsResult{}, err
	}
	items, options, err := t.rowsInput(ctx, p.Session, &read)
	if err != nil {
		return TranscriptRowsResult{}, err
	}
	// Only a window that reaches the session's tail has a running turn; an older page never does, so its
	// newest turn keeps its footer.
	options.Vendor, options.Running = session.Vendor, read.atTail && sessionWorking(session.State)
	options.MultiAgentCommands = vendor.MultiAgentCommands(session.Vendor)
	options.TextBudget = t.textBudget
	// The host's zone is the one of its clock: the real clock reads the process's local zone, read once at host
	// start, so a change of the OS time zone shows after the host restarts; a test clock names its own.
	options.Zone = t.deps.Clock.Now().Location()
	projection := transcript.Project(items, &options)
	result := rowsResult(&projection)
	t.recordImages(p.Session, &result)
	result.HasMore, result.PartialTurn = read.hasMore, read.partial
	if n := len(read.items); n > 0 {
		result.StartSequence, result.EndSequence = seqOf(read.items[0].Sequence), seqOf(read.items[n-1].Sequence)
		if read.hasMore {
			result.NextBefore = read.items[0].Sequence
		}
	}
	result.Sequence, err = storeRevision(session.LastSequence)
	if err != nil {
		return TranscriptRowsResult{}, err
	}
	return result, nil
}

func seqOf(sequence int64) uint64 { return uint64(max(sequence, 0)) }

// rowsInput builds the projection's input: the window's items, the live ones at the tail, and the facts
// about the cut and about the subagents outside the window.
func (t *Transcripts) rowsInput(ctx context.Context, session string, read *rowsRead) ([]transcript.RowItem, transcript.ProjectOptions, error) {
	items, err := t.rowItems(ctx, session, read.items)
	if err != nil {
		return nil, transcript.ProjectOptions{}, err
	}
	options := transcript.ProjectOptions{PartialTurn: read.partial, OpenTailTurn: read.openTail}
	if read.partial {
		options.Older = olderRowItems(read.older)
	}
	if options.KnownParents, err = t.knownParents(ctx, session, items, options.Older); err != nil {
		return nil, options, err
	}
	if read.atTail {
		live, liveErr := t.liveItems(ctx, session, items)
		if liveErr != nil {
			return nil, options, liveErr
		}
		items = append(items, live...)
	}
	runs, err := t.resumedStored(ctx, session, items)
	if err != nil {
		return nil, options, err
	}
	resumed, err := t.rowItems(ctx, session, runs)
	if err != nil {
		return nil, options, err
	}
	// The last lock decision: everything decrypted for this window has been read by now.
	if items, resumed, err = t.recheckLock(ctx, session, read, runs, items, resumed); err != nil {
		return nil, options, err
	}
	options.Resumed = rowsByID(resumed)
	return items, options, nil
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
		item := TranscriptRowItem{ID: ref.ID, Sequence: ref.Sequence, Revision: ref.Revision, Spec: projection.Specs[ref.ID]}
		if message, ok := projection.Messages[ref.ID]; ok {
			item.Message = &message
		}
		result.Items = append(result.Items, item)
	}
	return result
}

func rowItemOf(entry *TranscriptEntry) transcript.RowItem {
	view := &entry.View
	rowView := transcript.RowView{
		Text: view.Text, Title: view.Title, Input: view.Input, Link: view.Link, Files: view.Files, ExitCode: view.ExitCode,
		Truncated: view.Truncated, OmittedBytes: int64(view.OmittedBytes), Steps: view.Steps,
	}
	if view.Hook != nil {
		rowView.Hook = &transcript.RowHook{
			Name: view.Hook.Name, Event: view.Hook.Event, Outcome: view.Hook.Outcome,
			ExitCode: view.Hook.ExitCode, Answered: view.Hook.Answered,
		}
	}
	return transcript.RowItem{
		ID: entry.ID, TurnID: entry.TurnID, TurnOrigin: entry.TurnOrigin, Kind: entry.Kind, Sequence: entry.Sequence, Revision: entry.Revision,
		CreatedAt: transcript.ParseRowTime(entry.CreatedAt), UpdatedAt: transcript.ParseRowTime(entry.UpdatedAt),
		Locked: entry.ContentLocked, Meta: rowMetaOf(&entry.Metadata), View: rowView,
	}
}

func rowMetaOf(m *vendorstore.ItemMetadata) transcript.RowMeta {
	return transcript.RowMeta{
		Tool: m.Tool, Status: m.Status, ChangeKind: m.ChangeKind, RequestKind: m.RequestKind, Decision: m.Decision,
		Code: m.Code, Level: m.Level, ReasoningState: m.ReasoningState, TaskID: m.TaskID, Resumes: m.Resumes, Model: m.Model,
		ExitCode: m.ExitCode, DurationMillis: m.DurationMillis, LinesAdded: m.LinesAdded, LinesRemoved: m.LinesRemoved,
		StepCount: m.StepCount, InputTokens: m.InputTokens, OutputTokens: m.OutputTokens,
		FilesAdded: m.FilesAdded, FilesModified: m.FilesModified, FilesDeleted: m.FilesDeleted, FilesRenamed: m.FilesRenamed,
		Background: m.Background, Overlapped: m.Overlapped, Origin: m.Origin, WorkerID: m.WorkerID, CurrentStep: m.CurrentStep,
	}
}

// recheckLock rebuilds the window and the resumed runs from metadata when the vault locked while any of them
// or the live views were read: nothing from them or from the cache goes out.
func (t *Transcripts) recheckLock(
	ctx context.Context, session string, read *rowsRead, runs []vendorstore.StoredItem, items, resumed []transcript.RowItem,
) (window, outside []transcript.RowItem, err error) {
	if t.afterLiveItems != nil {
		t.afterLiveItems()
	}
	if t.unlocked() {
		return items, resumed, nil
	}
	if window, err = t.rowItemsAt(ctx, session, read.items, true); err != nil {
		return nil, nil, err
	}
	if outside, err = t.rowItemsAt(ctx, session, runs, true); err != nil {
		return nil, nil, err
	}
	return window, outside, nil
}
