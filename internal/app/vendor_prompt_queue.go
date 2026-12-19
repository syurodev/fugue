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
	// bytes is what the prompt holds in memory: its text and attachment data.
	bytes int
}

// The memory a queue may hold: a session's share and the whole host's. A
// session's share fits one turn at the attachment limits, so a queue cannot
// hold more than a few turns of the largest input.
const (
	maxQueuedBytesPerSession = 32 << 20
	maxQueuedBytesPerHost    = 128 << 20
)

// inputBytes is the memory an input holds.
func inputBytes(in *vendor.Input) int {
	n := len(in.Text)
	for i := range in.Attachments {
		n += len(in.Attachments[i].Data)
	}
	return n
}

type promptQueue struct {
	// publish tells subscribers a session's queue changed; bound once, before
	// any session runs.
	publish func(sessionID string)

	mu    sync.Mutex
	items map[string][]queuedPrompt
	// notices holds, per session, the host's line about prompts it dropped
	// without sending. It carries no prompt text.
	notices map[string]string
	// held is the bytes of every held prompt of every session.
	held int
}

func newPromptQueue() *promptQueue {
	return &promptQueue{items: map[string][]queuedPrompt{}, notices: map[string]string{}}
}

// Add appends a prompt, or refuses when the session already holds the most
// prompts or bytes, or the host holds the most bytes in all sessions. A new
// prompt clears the session's notice: the user is queueing again.
func (q *promptQueue) Add(sessionID string, p *queuedPrompt) error {
	q.mu.Lock()
	switch {
	case len(q.items[sessionID]) >= vendor.MaxQueuedPrompts:
		q.mu.Unlock()
		return errcode.New(errcode.FailedPrecondition, "the prompt queue is full")
	case q.sessionBytesLocked(sessionID)+p.bytes > maxQueuedBytesPerSession || q.held+p.bytes > maxQueuedBytesPerHost:
		q.mu.Unlock()
		return errcode.New(errcode.VendorCapacity, "the queued prompts hold the most memory they may")
	}
	q.items[sessionID] = append(q.items[sessionID], *p)
	q.held += p.bytes
	delete(q.notices, sessionID)
	q.mu.Unlock()
	q.emit(sessionID)
	return nil
}

func (q *promptQueue) sessionBytesLocked(sessionID string) int {
	n := 0
	for i := range q.items[sessionID] {
		n += q.items[sessionID][i].bytes
	}
	return n
}

// Notice returns the session's notice, empty when there is none.
func (q *promptQueue) Notice(sessionID string) string {
	q.mu.Lock()
	defer q.mu.Unlock()
	return q.notices[sessionID]
}

// SetNotice records what the host dropped without sending.
func (q *promptQueue) SetNotice(sessionID, notice string) {
	q.mu.Lock()
	q.notices[sessionID] = notice
	q.mu.Unlock()
	q.emit(sessionID)
}

// ClearNotice drops the session's notice and reports whether there was one.
func (q *promptQueue) ClearNotice(sessionID string) bool {
	q.mu.Lock()
	_, had := q.notices[sessionID]
	delete(q.notices, sessionID)
	q.mu.Unlock()
	if had {
		q.emit(sessionID)
	}
	return had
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

// Next removes and returns the oldest prompt.
func (q *promptQueue) Next(sessionID string) (queuedPrompt, bool) {
	q.mu.Lock()
	items := q.items[sessionID]
	if len(items) == 0 {
		q.mu.Unlock()
		return queuedPrompt{}, false
	}
	next := items[0]
	q.held -= next.bytes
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
		} else {
			q.held -= items[i].bytes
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
