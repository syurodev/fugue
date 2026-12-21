package app

// The subagent side of the rows projection: the runs of a session and the transcript of one run. Both read
// through indexed store queries (the Subagent items, the items nested under a task id), never a scan of the
// session, so a run older than any window is still found and a refresh costs what the runs cost.

import (
	"context"
	"fmt"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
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
	if _, err := t.deps.Store.Snapshot(ctx, session); err != nil {
		return TranscriptSubagents{}, transcriptSessionError(err)
	}
	items, err := t.subagentItems(ctx, session)
	if err != nil {
		return TranscriptSubagents{}, err
	}
	return transcript.ExtractSubagents(items, fallback), nil
}

// TranscriptSubagentRowsFor reads the Transcript view of one subagent run. It reads that run and the items
// nested under it only, not every run of the session.
func (t *Transcripts) TranscriptSubagentRowsFor(ctx context.Context, principal, session, run string) (TranscriptRowsResult, error) {
	if !IsLocalPrincipal(principal) {
		return TranscriptRowsResult{}, errcode.New(errcode.PermissionDenied, "only local principals may read transcripts")
	}
	if _, err := t.deps.Store.Snapshot(ctx, session); err != nil {
		return TranscriptRowsResult{}, transcriptSessionError(err)
	}
	stored, found, truncated, err := t.deps.Store.SubagentRun(ctx, session, run, rowsWindowCap)
	if err != nil {
		return TranscriptRowsResult{}, fmt.Errorf("read the subagent run: %w", err)
	}
	if !found {
		return TranscriptRowsResult{}, errcode.New(errcode.TranscriptItemNotFound, "the subagent run does not exist in this session")
	}
	items, err := t.rowItems(ctx, session, stored)
	if err != nil {
		return TranscriptRowsResult{}, err
	}
	if t.afterLiveItems != nil {
		t.afterLiveItems()
	}
	if !t.unlocked() {
		// The vault locked while the run was read: it is rebuilt from metadata, with no content.
		if items, err = t.rowItemsAt(ctx, session, stored, true); err != nil {
			return TranscriptRowsResult{}, err
		}
	}
	view := transcript.ExtractSubagents(items, 0)
	projection, ok := view.SubagentTranscript(run, t.deps.Clock.Now().Location())
	if !ok {
		return TranscriptRowsResult{}, errcode.New(errcode.TranscriptItemNotFound, "the subagent run does not exist in this session")
	}
	result := rowsResult(&projection)
	t.recordImages(session, &result)
	// Older nested items were left out: the run's transcript is the newest rowsWindowCap of them.
	result.HasMore = truncated
	return result, nil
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
