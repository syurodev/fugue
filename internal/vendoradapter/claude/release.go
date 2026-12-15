package claude

// Release of tracked items (FUG-255). The normalizer keeps a tool call,
// subagent or plan item only while a later frame can still name it:
//
//   - a tool call is released when its tool_result is applied (or, if the
//     result never comes, when its turn ends);
//   - a subagent is released when its run is done (final tool_result or
//     task_notification), together with the run state and every nested tool
//     call it owns; a background subagent that is still running survives the
//     turn end; its item stays in the bounded resume memory (subagent_resume.go);
//   - the session plan is replaced by the next plan item, so one stays.
//
// A frame that names a released id finds no item. Released ids are remembered
// in a small bounded ring (tombstones) so such a late frame is dropped with a
// DEBUG log instead of becoming an "Unsupported event" notice. Once an id also
// leaves the ring the frame is handled like any unknown id: a notice for a
// top-level tool_result or denial, nothing for a nested frame. No path panics
// or ends the session.

import (
	"github.com/syurodev/fugue/internal/transcript"
)

// maxMsgCounts caps the text ordinal counters, oldest message first.
const maxMsgCounts = 2048

// countText returns the next ordinal of key and bounds the counters.
func (n *Normalizer) countText(key string) int {
	if _, ok := n.msgCounts[key]; !ok {
		n.msgOrder = append(n.msgOrder, key)
		if len(n.msgOrder) > maxMsgCounts {
			delete(n.msgCounts, n.msgOrder[0])
			n.msgOrder = append(n.msgOrder[:0], n.msgOrder[1:]...)
		}
	}
	n.msgCounts[key]++
	return n.msgCounts[key]
}

// maxReleasedIDs bounds the tombstone ring; it is a safety net, not the
// mechanism that keeps the item maps small.
const maxReleasedIDs = 512

// releasedIDs remembers recently released ids in release order.
type releasedIDs struct {
	set   map[string]struct{}
	order []string
}

func (r *releasedIDs) add(id string) {
	if r.set == nil {
		r.set = map[string]struct{}{}
	}
	if _, ok := r.set[id]; ok {
		return
	}
	r.set[id] = struct{}{}
	r.order = append(r.order, id)
	if len(r.order) > maxReleasedIDs {
		delete(r.set, r.order[0])
		r.order = append(r.order[:0], r.order[1:]...)
	}
}

func (r *releasedIDs) has(id string) bool {
	_, ok := r.set[id]
	return ok
}

// lateFrame reports whether id was released, logging the dropped frame.
func (n *Normalizer) lateFrame(id, label string) bool {
	if !n.released.has(id) {
		return false
	}
	n.effectiveLogger().Debug("claude normalizer: late frame for released item",
		"session_id", n.session, "item_id", id, "event_type", label)
	return true
}

// releaseToolCall forgets one tool call item and its subagent ownership link.
func (n *Normalizer) releaseToolCall(id string) {
	if item := n.items[id]; item != nil {
		if meta, ok := item.Metadata.(transcript.ToolCallMetadata); ok && meta.TaskID != "" {
			if run := n.subagentRuns[meta.TaskID]; run != nil {
				delete(run.children, id)
			}
		}
	}
	delete(n.items, id)
	delete(n.parentSubagent, id)
	n.released.add(id)
}

// releaseSubagent forgets a subagent, its run state and its nested tool calls.
func (n *Normalizer) releaseSubagent(id string) {
	if run := n.subagentRuns[id]; run != nil {
		for child := range run.children {
			delete(n.items, child)
			delete(n.parentSubagent, child)
		}
		delete(n.subagentAlias, run.alias)
	}
	// The item outlives its release in the resume memory: a SendMessage can
	// bring the subagent back (FUG-333).
	n.rememberSubagent(n.items[id])
	delete(n.items, id)
	delete(n.subagentRuns, id)
	delete(n.subagentEvents, id)
	delete(n.parentSubagent, id)
	n.released.add(id)
}

// adoptChild records a nested tool call under the subagent that owns it.
func (n *Normalizer) adoptChild(parentID, childID string) {
	run := n.subagentRuns[parentID]
	if run == nil {
		return
	}
	if run.children == nil {
		run.children = map[string]struct{}{}
	}
	run.children[childID] = struct{}{}
}

// releaseTurn runs at turn end: it drops the turn's unanswered tool calls and
// every subagent that is not a running background run. Plan items stay (the
// next plan replaces them). msgCounts is not cleared here: a vendor may reuse
// a message id in a later turn, and a reset would mint the same text item id
// twice, which the store rejects. It is capped instead (countText).
func (n *Normalizer) releaseTurn() {
	for id, item := range n.items {
		if n.endsWithTurn(id, item) {
			if item.Kind == transcript.Subagent {
				n.releaseSubagent(id)
			} else {
				n.releaseToolCall(id)
			}
		}
	}
}

// endsWithTurn reports whether the turn end releases the item.
func (n *Normalizer) endsWithTurn(id string, item *transcript.Item) bool {
	if item.Kind == transcript.Subagent {
		run := n.subagentRuns[id]
		return run == nil || !run.background || run.done
	}
	if item.Kind != transcript.ToolCall {
		return false
	}
	// A nested call of a retained subagent goes with that subagent.
	meta, ok := item.Metadata.(transcript.ToolCallMetadata)
	return !ok || meta.TaskID == "" || n.subagentRuns[meta.TaskID] == nil
}

// trackedCounts reports the sizes of the maps this file bounds; tests use it.
func (n *Normalizer) trackedCounts() (items, runs, links, events, texts int) {
	n.mu.Lock()
	defer n.mu.Unlock()
	return len(n.items), len(n.subagentRuns), len(n.parentSubagent), len(n.subagentEvents), len(n.msgCounts)
}
