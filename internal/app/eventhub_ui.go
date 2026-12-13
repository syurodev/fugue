package app

import (
	"context"
	"strings"
)

// TopicUI is the prefix of the ephemeral, app-only ui topic of one workspace,
// "ui:<workspace_id>" (agent-ui UIA-17). It keeps no buffer: a request that no
// window of the workspace is subscribed to is dropped, never held for later.
const TopicUI = "ui:"

// EventUIRequest is the one event type of the ui topic.
const EventUIRequest = "ui.request"

const maxUIWorkspaceIDBytes = 128

// uiTopicName returns the topic of one workspace.
func uiTopicName(workspaceID string) string { return TopicUI + workspaceID }

// validUIWorkspaceID keeps the lazily created topics to plain identifiers, so
// a client cannot grow the topic table with arbitrary text.
func validUIWorkspaceID(id string) bool {
	if id == "" || len(id) > maxUIWorkspaceIDBytes {
		return false
	}
	for _, c := range id {
		if (c < 'a' || c > 'z') && (c < 'A' || c > 'Z') && (c < '0' || c > '9') && c != '-' && c != '_' {
			return false
		}
	}
	return true
}

// topicLocked finds a topic by name. A ui topic is created on its first
// subscription, because the workspaces are not known when the hub is built;
// the caller holds the hub mutex.
func (h *EventHub) topicLocked(name string) (*eventTopic, bool) {
	if t, ok := h.topics[name]; ok {
		return t, true
	}
	id, isUI := strings.CutPrefix(name, TopicUI)
	if !isUI || !validUIWorkspaceID(id) {
		return nil, false
	}
	t := &eventTopic{
		name: name, kind: topicEphemeral, appOnly: true,
		// The snapshot of the ui topic is always empty (UIA-17).
		snapshot: func(context.Context) ([]byte, error) { return []byte("{}"), nil },
	}
	h.topics[name] = t
	return t, true
}

// PublishUI fans one ui request out to the app windows subscribed to the
// workspace's ui topic and reports how many it reached. The event never enters
// the catch-up ring, so a window that subscribes later never sees it.
func (h *EventHub) PublishUI(workspaceID string, payload []byte) int {
	h.mu.Lock()
	defer h.mu.Unlock()
	t, ok := h.topics[uiTopicName(workspaceID)]
	if !ok || h.ended || len(t.subs) == 0 {
		return 0
	}
	t.lastSeq++
	h.fanOutLocked(t, Event{Seq: t.lastSeq, Type: EventUIRequest, Payload: payload})
	return len(t.subs)
}
