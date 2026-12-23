package claude

// Subagent runs (FUG-238, vendor-runtime §5.1.1). The CLI names its subagent
// tool Agent (Task in older builds). A background subagent answers its tool
// call at once with a launch receipt, so the tool result says nothing about
// the run: its life is reported by system/task_started, task_progress and
// task_notification frames, matched to the subagent item by tool_use_id.
// Progress becomes throttled revisions of the item, never one per frame, and
// the vendor's own text (the launch receipt, the prompt) never reaches it.

import (
	"encoding/json"
	"maps"
	"slices"
	"time"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	toolTask  = "Task"
	toolAgent = "Agent"

	// subagentProgressInterval is the least run time, by the vendor's own
	// duration counter, between two progress revisions of one subagent. The
	// counter keeps the normalizer free of a clock.
	subagentProgressInterval = 5 * time.Second

	subagentRunning   = "running"
	subagentCancelled = "cancelled"
	subagentUnknown   = "unknown"

	subtypeTaskStarted = "task_started"

	taskStatusCompleted = "completed"
	taskStatusStopped   = "stopped"
)

type wireTaskFrame struct {
	TaskID         string `json:"task_id"`
	ToolUseID      string `json:"tool_use_id"`
	IsBackgrounded bool   `json:"is_backgrounded"`
	Status         string `json:"status"`
	Summary        string `json:"summary"`
	LastToolName   string `json:"last_tool_name"`
	Usage          struct {
		ToolUses   int   `json:"tool_uses"`
		DurationMS int64 `json:"duration_ms"`
	} `json:"usage"`
}

// subagentRun is what the normalizer keeps of one subagent besides its item.
type subagentRun struct {
	background bool
	done       bool
	// mark is the vendor duration at the last progress revision; marked is
	// false until the first one, which is never throttled.
	mark   time.Duration
	marked bool
	// children are the nested tool calls the run owns, by tool_use id.
	children map[string]struct{}
	// alias is the SendMessage tool_use id a resumed run reports under.
	alias string
	// baseSteps and baseDuration are what the runs before a resume had
	// already counted: the CLI reports usage per run, so a resumed run starts
	// again from zero and its tally is added to these (FUG-333).
	baseSteps    int
	baseDuration time.Duration
}

// registerSubagent starts tracking the subagent a tool call launched.
func (n *Normalizer) registerSubagent(id string, background bool) {
	if n.subagentRuns == nil {
		n.subagentRuns = map[string]*subagentRun{}
	}
	n.subagentRuns[id] = &subagentRun{background: background}
}

// backgroundAgents counts the subagents still running detached.
func (n *Normalizer) backgroundAgents() int {
	count := 0
	for _, run := range n.subagentRuns {
		if run.background && !run.done {
			count++
		}
	}
	return count
}

// resetActivity ends the turn's live state; the subagents detached from the
// turn outlive it and keep their count.
func (n *Normalizer) resetActivity() {
	n.activity = vendor.Activity{BackgroundAgents: n.backgroundAgents()}
}

func subagentStatusDone(status string) bool {
	switch status {
	case toolSucceeded, toolFailed, subagentCancelled, subagentUnknown:
		return true
	}
	return false
}

// openSubagent finds the running subagent a task frame names: its item, its
// run and its metadata. A frame whose tool_use_id names no subagent (a
// background shell, a run of an earlier process) or one that already ended
// changes nothing.
func (n *Normalizer) openSubagent(toolUseID string) (*transcript.Item, *subagentRun, transcript.SubagentMetadata, bool) {
	item, run, meta, ok := n.findSubagent(toolUseID)
	if !ok || subagentStatusDone(meta.Status) {
		return nil, nil, transcript.SubagentMetadata{}, false
	}
	return item, run, meta, true
}

// findSubagent is openSubagent without the check that the run has not ended.
func (n *Normalizer) findSubagent(toolUseID string) (*transcript.Item, *subagentRun, transcript.SubagentMetadata, bool) {
	item, run := n.items[toolUseID], n.subagentRuns[toolUseID]
	if item == nil || run == nil || item.Kind != transcript.Subagent {
		return nil, nil, transcript.SubagentMetadata{}, false
	}
	meta, ok := item.Metadata.(transcript.SubagentMetadata)
	return item, run, meta, ok
}

// normalizeTaskFrame maps task_started, task_progress and task_notification.
func (n *Normalizer) normalizeTaskFrame(line []byte, env *envelope) Observation {
	var w wireTaskFrame
	if json.Unmarshal(line, &w) != nil {
		return n.unsupported(env, "system/"+env.Subtype)
	}
	id, resumed := n.subagentFor(env, &w)
	// A resumed item still carries the status its previous run ended with.
	item, run, meta, ok := n.findSubagent(id)
	if !ok || (!resumed && subagentStatusDone(meta.Status)) {
		n.logIgnoredFrame(env)
		return Observation{}
	}
	var update Update
	switch env.Subtype {
	case subtypeTaskStarted:
		run.background = run.background || w.IsBackgrounded
		meta.Status, meta.TaskID, meta.Background = subagentRunning, w.TaskID, run.background
		update = n.reviseSubagent(item, &meta, nil)
	case "task_progress":
		if update, ok = n.progressSubagent(item, run, &meta, &w); !ok {
			return Observation{}
		}
	default:
		run.done = true
		meta.Status = taskStatusOf(w.Status)
		meta.Steps, meta.Duration = run.baseSteps+w.Usage.ToolUses, run.baseDuration+durationOf(w.Usage.DurationMS)
		update = n.reviseSubagent(item, &meta, &w.Summary)
	}
	if run.done {
		n.releaseSubagent(id)
	}
	// The live count rides the observation like any other activity change.
	n.activity.BackgroundAgents = n.backgroundAgents()
	if !resumed {
		return Observation{Updates: []Update{update}}
	}
	return Observation{Updates: n.withResumeLink(&update, w.ToolUseID, id)}
}

// progressSubagent revises the item with the latest tally unless the last
// revision is too recent or nothing it shows changed.
func (n *Normalizer) progressSubagent(item *transcript.Item, run *subagentRun, meta *transcript.SubagentMetadata, w *wireTaskFrame) (Update, bool) {
	// The throttle reads the run's own counter; the item shows the total.
	runElapsed := durationOf(w.Usage.DurationMS)
	if run.marked && runElapsed-run.mark < subagentProgressInterval {
		return Update{}, false
	}
	steps, elapsed := run.baseSteps+w.Usage.ToolUses, run.baseDuration+runElapsed
	if meta.Status == subagentRunning && meta.Steps == steps && meta.Duration == elapsed && (w.LastToolName == "" || meta.ToolName == w.LastToolName) {
		return Update{}, false
	}
	run.mark, run.marked = runElapsed, true
	meta.Status, meta.Steps, meta.Duration = subagentRunning, steps, elapsed
	if w.LastToolName != "" {
		meta.ToolName = w.LastToolName
	}
	return n.reviseSubagent(item, meta, nil), true
}

// reviseSubagent stores the next revision of a subagent item; result, when
// given, replaces the final summary.
func (n *Normalizer) reviseSubagent(item *transcript.Item, meta *transcript.SubagentMetadata, result *string) Update {
	before := *item
	next := bumpRevision(item)
	next.Metadata = *meta
	if content, ok := next.Content.(transcript.SubagentContent); ok && result != nil {
		content.Result = *result
		next.Content = content
	}
	*item = next
	return Update{Before: before, After: next}
}

func taskStatusOf(status string) string {
	switch status {
	case taskStatusCompleted:
		return toolSucceeded
	case taskStatusStopped:
		return subagentCancelled
	}
	return toolFailed
}

func durationOf(millis int64) time.Duration { return time.Duration(millis) * time.Millisecond }

// abandonedSubagents settles the background subagents still running when the
// process stream ends: they died with the process, so their end is unknown.
func (n *Normalizer) abandonedSubagents() []Update {
	var updates []Update
	for _, id := range slices.Sorted(maps.Keys(n.subagentRuns)) {
		item, run, meta, ok := n.openSubagent(id)
		if !ok || !run.background {
			continue
		}
		run.done = true
		meta.Status = subagentUnknown
		updates = append(updates, n.reviseSubagent(item, &meta, nil))
		n.releaseSubagent(id)
	}
	return updates
}
