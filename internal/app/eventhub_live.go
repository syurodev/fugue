package app

// PublishLive fans an event out to a durable topic's live subscribers without
// committing it: the event carries the sequence the owner passes (the newest
// committed one), is never added to catch-up and never moves the topic's
// sequence. It is for transient state a restart may forget — a subscriber that
// misses it reads the owner's current value from the next snapshot. A
// latest-for-key event may be coalesced or dropped under pressure; the owner
// publishes a key's final state as one that is not.
func (h *EventHub) PublishLive(name string, ev Event) {
	h.mu.Lock()
	defer h.mu.Unlock()
	t, ok := h.topics[name]
	if !ok || t.kind != topicDurable {
		return
	}
	ev.Live = true
	h.fanOutLocked(t, ev)
}
