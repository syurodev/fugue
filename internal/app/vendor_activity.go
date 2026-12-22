package app

// The live activity of a running vendor turn (vendor-runtime §5.1.1, host-api
// v0.28): queued, requesting or a vendor status, plus the thinking tokens so
// far. It lives in memory only: nothing here touches the store or a log, and a
// host restart forgets it. Changes reach the vendor-sessions topic at most
// four times a second per session, and the last change is always sent.

import (
	"context"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vendor"
)

// activityInterval is the shortest gap between two published changes of one
// session: four per second.
const activityInterval = 250 * time.Millisecond

type activityEntry struct {
	current  vendor.Activity
	lastSent time.Time
	sent     bool
	// waiting is set while a trailing send is scheduled; it carries whatever
	// the latest value is when it fires.
	waiting bool
}

type activityBoard struct {
	clk   clock.Clock
	spawn func(string, func(context.Context) error) *supervise.Task
	// publish is bound once, before any session runs.
	publish func(sessionID string, activity vendor.Activity)

	mu       sync.Mutex
	sessions map[string]*activityEntry
	models   map[string]string
	// notes holds the line about an effort a model change reset.
	notes map[string]string
}

func newActivityBoard(clk clock.Clock, spawn func(string, func(context.Context) error) *supervise.Task) *activityBoard {
	return &activityBoard{clk: clk, spawn: spawn, sessions: map[string]*activityEntry{}, models: map[string]string{}, notes: map[string]string{}}
}

// Get returns the session's current activity; the zero value when none.
func (b *activityBoard) Get(sessionID string) vendor.Activity {
	b.mu.Lock()
	defer b.mu.Unlock()
	if e := b.sessions[sessionID]; e != nil {
		return e.current
	}
	return vendor.Activity{}
}

// Set records the session's new activity and publishes it, now or after the
// throttle gap.
func (b *activityBoard) Set(sessionID string, activity vendor.Activity) {
	b.mu.Lock()
	e := b.sessions[sessionID]
	if e == nil {
		if activity == (vendor.Activity{}) {
			b.mu.Unlock()
			return
		}
		e = &activityEntry{}
		b.sessions[sessionID] = e
	}
	if e.current == activity {
		b.mu.Unlock()
		return
	}
	e.current = activity
	if e.waiting {
		b.mu.Unlock()
		return
	}
	now := b.clk.Now()
	if wait := e.lastSent.Add(activityInterval).Sub(now); e.sent && wait > 0 {
		e.waiting = true
		b.mu.Unlock()
		b.spawn("app.vendor-activity", func(ctx context.Context) error {
			b.sendLater(ctx, sessionID, wait)
			return nil
		})
		return
	}
	e.lastSent, e.sent = now, true
	b.mu.Unlock()
	b.emit(sessionID, activity)
}

// sendLater waits out the throttle gap and publishes the latest value. The
// host stopping ends the wait; nothing is owed then.
func (b *activityBoard) sendLater(ctx context.Context, sessionID string, wait time.Duration) {
	timer := b.clk.NewTimer(wait)
	defer timer.Stop()
	select {
	case <-timer.C():
	case <-ctx.Done():
		return
	}
	b.mu.Lock()
	e := b.sessions[sessionID]
	if e == nil {
		b.mu.Unlock()
		return
	}
	e.waiting = false
	e.lastSent, e.sent = b.clk.Now(), true
	latest := e.current
	if latest == (vendor.Activity{}) {
		delete(b.sessions, sessionID)
	}
	b.mu.Unlock()
	b.emit(sessionID, latest)
}

// Forget clears the session's activity when its actor ends and drops its
// bookkeeping once the final clear has been sent.
func (b *activityBoard) Forget(sessionID string) {
	b.Set(sessionID, vendor.Activity{})
	b.mu.Lock()
	defer b.mu.Unlock()
	delete(b.models, sessionID)
	delete(b.notes, sessionID)
	if e := b.sessions[sessionID]; e != nil && !e.waiting && e.current == (vendor.Activity{}) {
		delete(b.sessions, sessionID)
	}
}

func (b *activityBoard) SetModel(sessionID, model string) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.models[sessionID] = model
}

func (b *activityBoard) GetModel(sessionID string) (string, bool) {
	b.mu.Lock()
	defer b.mu.Unlock()
	m, ok := b.models[sessionID]
	return m, ok
}

func (b *activityBoard) SetEffortNote(sessionID, note string) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.notes[sessionID] = note
}

func (b *activityBoard) EffortNote(sessionID string) string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.notes[sessionID]
}

func (b *activityBoard) emit(sessionID string, activity vendor.Activity) {
	if b.publish != nil {
		b.publish(sessionID, activity)
	}
}

// Activity returns the live activity of a session's running turn.
func (m *VendorSessions) Activity(sessionID string) vendor.Activity {
	return m.activity.Get(sessionID)
}
