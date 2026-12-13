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

// maxUITopics caps the lazily created ui topics: one per workspace with a
// window open, far fewer than a client could name.
const maxUITopics = 64

// isUITopic reports whether a topic name is in the ui namespace.
func isUITopic(name string) bool { return strings.HasPrefix(name, TopicUI) }

// topicLocked finds a topic by name. A ui topic is created on its first
// subscription, because the workspaces are not known when the hub is built,
// and only for an app principal: a denied caller inserts nothing. The topic is
// removed when its last subscriber closes. The caller holds the hub mutex.
func (h *EventHub) topicLocked(name, principal string) (*eventTopic, bool) {
	if t, ok := h.topics[name]; ok {
		return t, true
	}
	id, isUI := strings.CutPrefix(name, TopicUI)
	if !isUI || !validUIWorkspaceID(id) || !IsAppPrincipal(principal) || h.uiTopicsLocked() >= maxUITopics {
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

func (h *EventHub) uiTopicsLocked() int {
	n := 0
	for name := range h.topics {
		if isUITopic(name) {
			n++
		}
	}
	return n
}

// dropEmptyUITopicLocked deletes a ui topic nobody listens to; the caller
// holds the hub mutex.
func (h *EventHub) dropEmptyUITopicLocked(t *eventTopic) {
	if isUITopic(t.name) && len(t.subs) == 0 {
		delete(h.topics, t.name)
	}
}

// PublishUI fans one ui request out to the app windows subscribed to the
// workspace's ui topic and reports how many took it. A window whose queue
// refused the event does not count, so the agent is told no_window rather than
// delivered. The event never enters the catch-up ring, so a window that
// subscribes later never sees it.
func (h *EventHub) PublishUI(workspaceID string, payload []byte) int {
	h.mu.Lock()
	defer h.mu.Unlock()
	t, ok := h.topics[uiTopicName(workspaceID)]
	if !ok || h.ended || len(t.subs) == 0 {
		return 0
	}
	t.lastSeq++
	ev := Event{Seq: t.lastSeq, Type: EventUIRequest, Payload: payload}
	delivered := 0
	for _, s := range t.subs {
		if s.offer(ev) == offerDelivered {
			delivered++
		}
	}
	return delivered
}
