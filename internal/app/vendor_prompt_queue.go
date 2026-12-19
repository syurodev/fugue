package app

// The prompt queue (FUG-414): prompts a user sends during a turn of a vendor
// that cannot steer (Antigravity), held until the turn ends. It lives in memory
// only, so a host restart loses it, and its text is never logged or audited. The
// session's actor adds and drains; any goroutine may list or cancel.

import (
	"sync"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// QueuedPromptView is one held prompt as a client sees it.
type QueuedPromptView struct {
	ID              string
	Preview         string
	AttachmentCount int
}

type queuedPrompt struct {
	view  QueuedPromptView
	input vendor.Input
}

type promptQueue struct {
	// publish tells subscribers a session's queue changed; bound once, before
	// any session runs.
	publish func(sessionID string)

	mu    sync.Mutex
	items map[string][]queuedPrompt
}

func newPromptQueue() *promptQueue {
	return &promptQueue{items: map[string][]queuedPrompt{}}
}

// Add appends a prompt, or refuses when the session already holds the most.
func (q *promptQueue) Add(sessionID string, p *queuedPrompt) error {
	q.mu.Lock()
	if len(q.items[sessionID]) >= vendor.MaxQueuedPrompts {
		q.mu.Unlock()
		return errcode.New(errcode.FailedPrecondition, "the prompt queue is full")
	}
	q.items[sessionID] = append(q.items[sessionID], *p)
	q.mu.Unlock()
	q.emit(sessionID)
	return nil
}

// List returns the session's held prompts, oldest first.
func (q *promptQueue) List(sessionID string) []QueuedPromptView {
	q.mu.Lock()
	defer q.mu.Unlock()
	out := make([]QueuedPromptView, 0, len(q.items[sessionID]))
	for i := range q.items[sessionID] {
		out = append(out, q.items[sessionID][i].view)
	}
	return out
}

// Len is how many prompts the session holds.
func (q *promptQueue) Len(sessionID string) int {
	q.mu.Lock()
	defer q.mu.Unlock()
	return len(q.items[sessionID])
}

// Next removes and returns the oldest prompt.
func (q *promptQueue) Next(sessionID string) (queuedPrompt, bool) {
	q.mu.Lock()
	items := q.items[sessionID]
	if len(items) == 0 {
		q.mu.Unlock()
		return queuedPrompt{}, false
	}
	next := items[0]
	q.setLocked(sessionID, items[1:])
	q.mu.Unlock()
	q.emit(sessionID)
	return next, true
}

// Cancel drops the prompt with this id, or every prompt when id is empty, and
// returns how many it dropped.
func (q *promptQueue) Cancel(sessionID, id string) int {
	q.mu.Lock()
	items := q.items[sessionID]
	kept := make([]queuedPrompt, 0, len(items))
	for i := range items {
		if id != "" && items[i].view.ID != id {
			kept = append(kept, items[i])
		}
	}
	dropped := len(items) - len(kept)
	q.setLocked(sessionID, kept)
	q.mu.Unlock()
	if dropped > 0 {
		q.emit(sessionID)
	}
	return dropped
}

func (q *promptQueue) setLocked(sessionID string, items []queuedPrompt) {
	if len(items) == 0 {
		delete(q.items, sessionID)
		return
	}
	q.items[sessionID] = items
}

func (q *promptQueue) emit(sessionID string) {
	if q.publish != nil {
		q.publish(sessionID)
	}
}
