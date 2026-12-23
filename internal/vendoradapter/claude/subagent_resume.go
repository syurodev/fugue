package claude

// Resumed subagents (FUG-333). The lead resumes an ended subagent with a
// SendMessage call. The CLI reports that run under the SendMessage tool_use id
// (task_started, task_progress, task_notification) but the same task id, while
// the nested frames keep the original Agent tool_use id and can arrive after
// the lead's result. So the stable identity of a subagent is its task id: an
// ended subagent is remembered by task id, and a task_started that names a
// remembered task under a new tool_use id reopens the original item and makes
// that id an alias of it until the run ends. After a host restart the host
// seeds the same memory from the subagent items it stored (SeedSubagents).

import (
	"slices"

	"github.com/syurodev/fugue/internal/transcript"
)

// maxResumableSubagents bounds the ended subagents kept for a resume, oldest
// first out. A session rarely resumes more than a few; the cap only stops a
// long session from holding every result summary it ever produced.
const maxResumableSubagents = 128

// resumableSubagents holds the last state of ended subagents by task id.
type resumableSubagents struct {
	byTask map[string]*transcript.Item
	order  []string
}

func (r *resumableSubagents) remember(taskID string, item *transcript.Item) {
	if r.byTask == nil {
		r.byTask = map[string]*transcript.Item{}
	}
	if _, ok := r.byTask[taskID]; !ok {
		r.order = append(r.order, taskID)
	}
	r.byTask[taskID] = item
	for len(r.order) > maxResumableSubagents {
		delete(r.byTask, r.order[0])
		r.order = r.order[1:]
	}
}

// take removes and returns the subagent of a task, or nil.
func (r *resumableSubagents) take(taskID string) *transcript.Item {
	item := r.byTask[taskID]
	if item == nil {
		return nil
	}
	delete(r.byTask, taskID)
	r.order = slices.DeleteFunc(r.order, func(id string) bool { return id == taskID })
	return item
}

// rememberSubagent keeps an item that is leaving the live maps so a later
// resume can reopen it. An item the CLI never started has no task id and
// cannot be named by a resume.
func (n *Normalizer) rememberSubagent(item *transcript.Item) {
	if item == nil || item.Kind != transcript.Subagent {
		return
	}
	if meta, ok := item.Metadata.(transcript.SubagentMetadata); ok && meta.TaskID != "" {
		n.resumable.remember(meta.TaskID, item)
	}
}

// SeedSubagents loads the subagent items a resumed session stored, so a
// resume of one of them in this process reopens it. A seeded item keeps its
// stored status: it only runs again when the CLI reports a resume.
func (n *Normalizer) SeedSubagents(items []transcript.Item) {
	n.mu.Lock()
	defer n.mu.Unlock()
	for i := range items {
		item := items[i]
		n.rememberSubagent(&item)
	}
}

// subagentFor names the subagent a task frame is about: the original id behind
// an alias, the frame's own tool_use id, or, for a task_started that resumes an
// ended subagent, the original id after the item is reopened (resumed is true).
func (n *Normalizer) subagentFor(env *envelope, w *wireTaskFrame) (id string, resumed bool) {
	if original, ok := n.subagentAlias[w.ToolUseID]; ok {
		return original, false
	}
	if env.Subtype == subtypeTaskStarted {
		if original := n.reopenSubagent(w); original != "" {
			return original, true
		}
	}
	return w.ToolUseID, false
}

// reopenSubagent revives the ended subagent of w's task under w's tool_use id.
// The SendMessage call itself is a live tool call item at this point, which is
// fine; a tool_use id that names a live subagent is a first launch, never a
// resume.
func (n *Normalizer) reopenSubagent(w *wireTaskFrame) string {
	if w.TaskID == "" {
		return ""
	}
	if live := n.items[w.ToolUseID]; live != nil && live.Kind == transcript.Subagent {
		return ""
	}
	item := n.resumable.take(w.TaskID)
	if item == nil {
		return ""
	}
	n.items[item.ID] = item
	// A resumed run is detached from its tool call by definition, whatever
	// is_backgrounded says: it must outlive the lead's result, after which its
	// nested frames still arrive.
	n.registerSubagent(item.ID, true)
	if meta, ok := item.Metadata.(transcript.SubagentMetadata); ok {
		n.subagentRuns[item.ID].baseSteps, n.subagentRuns[item.ID].baseDuration = meta.Steps, meta.Duration
	}
	if w.ToolUseID != item.ID {
		if n.subagentAlias == nil {
			n.subagentAlias = map[string]string{}
		}
		n.subagentAlias[w.ToolUseID] = item.ID
		n.subagentRuns[item.ID].alias = w.ToolUseID
	}
	return item.ID
}

// withResumeLink adds, after the reopened subagent's update, the one that makes
// the SendMessage call name it.
func (n *Normalizer) withResumeLink(reopened *Update, toolUseID, subagentID string) []Update {
	if link, linked := n.linkResume(toolUseID, subagentID); linked {
		return []Update{*reopened, link}
	}
	return []Update{*reopened}
}

// linkResume records on the SendMessage call which subagent item it brought
// back, so its row can name that run. Only the id is kept. A call whose result
// already released it keeps no link; the CLI reports the task before the
// result.
func (n *Normalizer) linkResume(toolUseID, subagentID string) (Update, bool) {
	item := n.items[toolUseID]
	if item == nil || item.Kind != transcript.ToolCall {
		return Update{}, false
	}
	meta, ok := item.Metadata.(transcript.ToolCallMetadata)
	// The frame is vendor data: only a SendMessage resumes, and no other call's
	// row may be relabelled by it.
	if !ok || meta.ToolName != toolSendMessage {
		return Update{}, false
	}
	before := *item
	next := bumpRevision(item)
	meta.Resumes = subagentID
	next.Metadata = meta
	*item = next
	return Update{Before: before, After: next}, true
}

// logIgnoredFrame records, without any content, that a task or nested frame
// named no subagent, so a subagent that stays silent can be diagnosed from the
// frame shapes alone.
func (n *Normalizer) logIgnoredFrame(env *envelope) {
	n.effectiveLogger().Debug("claude normalizer: frame names no subagent",
		"session_id", n.session,
		"event_type", env.Type,
		"event_subtype", env.Subtype,
		"has_parent_tool_use_id", env.ParentToolUseID != "",
		"has_task_id", env.TaskID != "",
		"has_tool_use_id", env.ToolUseID != "",
	)
}
