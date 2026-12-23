package app

// The subagent side of the rows projection: the runs of a session and the transcript of one run. Both read
// through indexed store queries (the Subagent items, the items nested under a task id), never a scan of the
// session, so a run older than any window is still found and a refresh costs what the runs cost.

import (
	"context"
	"fmt"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// subagentItems reads the Subagent items of the session and the items nested under them, oldest first.
func (t *Transcripts) subagentItems(ctx context.Context, session string) ([]transcript.RowItem, error) {
	stored, err := t.deps.Store.SubagentRelated(ctx, session, subagentRelatedCap)
	if err != nil {
		return nil, fmt.Errorf("read the subagent items: %w", err)
	}
	return t.rowItems(ctx, session, stored)
}

// TranscriptSubagentsFor reads the subagent runs of a session. fallback is how many background runs the
// client knows of from elsewhere; the header summary counts at least that many.
func (t *Transcripts) TranscriptSubagentsFor(ctx context.Context, principal, session string, fallback int64) (TranscriptSubagents, error) {
	if !IsLocalPrincipal(principal) {
		return TranscriptSubagents{}, errcode.New(errcode.PermissionDenied, "only local principals may read transcripts")
	}
	snapshot, err := t.deps.Store.Snapshot(ctx, session)
	if err != nil {
		return TranscriptSubagents{}, transcriptSessionError(err)
	}
	items, err := t.subagentItems(ctx, session)
	if err != nil {
		return TranscriptSubagents{}, err
	}
	view := transcript.ExtractSubagents(items, fallback)
	labelSubagents(view.Runs, snapshot.Vendor)
	return view, nil
}

// labelSubagents names who runs each subagent: the session's vendor, then the model when it is known.
func labelSubagents(runs []transcript.SubagentRun, vendor string) {
	label := vendorLabel(vendor)
	for i := range runs {
		runs[i].AgentLabel = strings.TrimSpace(label + " " + runs[i].Model)
	}
}

// TranscriptSubagentRowsParams are the subagent rows request's domain fields.
type TranscriptSubagentRowsParams struct {
	Session, Run string
	// Before pages older children: 0 is the newest page, else the NextBefore of the page before.
	Before int64
	// Limit counts the run's children a page holds; 0 is rowsWindowCap, and a larger value is cut to it.
	Limit int
}

// TranscriptSubagentRowsFor reads one page of the Transcript view of a subagent run. It reads that run and
// the items nested under it only, not every run of the session. The prompt and the model line come with the
// oldest page, the report and the live dots with the newest.
func (t *Transcripts) TranscriptSubagentRowsFor(ctx context.Context, principal string, p *TranscriptSubagentRowsParams) (TranscriptRowsResult, error) {
	if !IsLocalPrincipal(principal) {
		return TranscriptRowsResult{}, errcode.New(errcode.PermissionDenied, "only local principals may read transcripts")
	}
	if p.Before < 0 || p.Limit < 0 {
		return TranscriptRowsResult{}, errcode.New(errcode.InvalidArgument, "transcript rows cursor and limit must not be negative")
	}
	if _, err := t.deps.Store.Snapshot(ctx, p.Session); err != nil {
		return TranscriptRowsResult{}, transcriptSessionError(err)
	}
	limit := rowsWindowCap
	if p.Limit > 0 {
		limit = min(p.Limit, rowsWindowCap)
	}
	stored, items, truncated, err := t.readSubagentRun(ctx, p, limit)
	if err != nil {
		return TranscriptRowsResult{}, err
	}
	view := transcript.ExtractSubagents(items, 0)
	page := transcript.SubagentPage{Older: p.Before > 0, More: truncated}
	projection, ok := view.SubagentTranscript(p.Run, t.deps.Clock.Now().Location(), page)
	if !ok {
		return TranscriptRowsResult{}, errcode.New(errcode.TranscriptItemNotFound, "the subagent run does not exist in this session")
	}
	result := rowsResult(&projection)
	t.recordImages(p.Session, &result)
	// Older nested items were left out: the page is the newest limit of them below the cursor.
	result.HasMore = truncated
	if truncated {
		result.NextBefore = oldestChildSequence(stored, p.Run)
	}
	return result, nil
}

// readSubagentRun reads one page of a run from the store as row items. The items carry no content when the
// vault is locked, or locks while they are read.
func (t *Transcripts) readSubagentRun(ctx context.Context, p *TranscriptSubagentRowsParams, limit int) (stored []vendorstore.StoredItem, items []transcript.RowItem, truncated bool, err error) {
	stored, found, truncated, err := t.deps.Store.SubagentRun(ctx, p.Session, p.Run, p.Before, limit)
	if err != nil {
		return nil, nil, false, fmt.Errorf("read the subagent run: %w", err)
	}
	if !found {
		return nil, nil, false, errcode.New(errcode.TranscriptItemNotFound, "the subagent run does not exist in this session")
	}
	if items, err = t.rowItems(ctx, p.Session, stored); err != nil {
		return nil, nil, false, err
	}
	if t.afterLiveItems != nil {
		t.afterLiveItems()
	}
	if !t.unlocked() {
		// The vault locked while the run was read: it is rebuilt from metadata, with no content.
		if items, err = t.rowItemsAt(ctx, p.Session, stored, true); err != nil {
			return nil, nil, false, err
		}
	}
	return stored, items, truncated, nil
}

// oldestChildSequence is the lowest sequence among the run's nested items: the cursor of the next older page.
func oldestChildSequence(stored []vendorstore.StoredItem, run string) int64 {
	var oldest int64
	for i := range stored {
		if stored[i].ID != run && (oldest == 0 || stored[i].Sequence < oldest) {
			oldest = stored[i].Sequence
		}
	}
	return oldest
}

// knownParents maps the ids and task ids of the subagent items that parent the window's nested items to the
// parent's id, so a child inside the window whose parent lies outside it is recognised as a child. It looks
// up exactly the distinct task ids the window and the cut turn's earlier items carry, so a parent of any age
// is found, and it reads nothing when no item carries a task id.
func (t *Transcripts) knownParents(ctx context.Context, session string, window, older []transcript.RowItem) (map[string]string, error) {
	tasks := distinctTaskIDs(window, older)
	parents := make(map[string]string, 2*len(tasks))
	if len(tasks) == 0 {
		return parents, nil
	}
	found, err := t.deps.Store.ParentCandidates(ctx, session, tasks)
	if err != nil {
		return nil, fmt.Errorf("read the parents of the nested items: %w", err)
	}
	named := make(map[string]bool, len(tasks))
	for _, task := range tasks {
		named[task] = true
	}
	for i := range found {
		item := &found[i]
		if named[item.ID] {
			// An item named by a task id is that task's parent, whatever its kind (an older vendor's Task call).
			parents[item.ID] = item.ID
		}
		task := item.Metadata.TaskID
		if _, taken := parents[task]; item.Kind == string(transcript.Subagent) && named[task] && !taken {
			parents[task] = item.ID
		}
	}
	return parents, nil
}

// distinctTaskIDs lists, in first-seen order, the task ids the items carry.
func distinctTaskIDs(lists ...[]transcript.RowItem) []string {
	seen := map[string]bool{}
	var tasks []string
	for _, items := range lists {
		for i := range items {
			if id := items[i].Meta.TaskID; id != "" && !seen[id] {
				seen[id] = true
				tasks = append(tasks, id)
			}
		}
	}
	return tasks
}
