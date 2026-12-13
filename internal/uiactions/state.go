package uiactions

import (
	"sync"
	"time"
)

// sweepAbove is the map size above which a call also drops expired entries,
// so the state of ended sessions cannot grow without bound and no goroutine
// is needed to clean it.
const sweepAbove = 256

type pairKey struct{ session, screen string }

type openedItem struct {
	itemID string
	at     time.Time
}

// state is the in-memory memory of the service: the sliding windows of the
// two rate limits (UIA-11), the mutes a declined draft creates (UIA-19) and
// the item each session last opened per screen. Every time comes from the
// caller's injected clock.
type state struct {
	mu         sync.Mutex
	sessions   map[string][]time.Time
	workspaces map[string][]time.Time
	mutes      map[pairKey]time.Time
	opened     map[pairKey]openedItem
}

func newState() *state {
	return &state{
		sessions: map[string][]time.Time{}, workspaces: map[string][]time.Time{},
		mutes: map[pairKey]time.Time{}, opened: map[pairKey]openedItem{},
	}
}

// within returns the timestamps still inside the window ending at now.
func within(stamps []time.Time, now time.Time) []time.Time {
	cut := now.Add(-RateWindow)
	i := 0
	for i < len(stamps) && !stamps[i].After(cut) {
		i++
	}
	return stamps[i:]
}

// admit counts one open or prefill against the session and the workspace and
// reports whether it may go on. A refused request is not counted again, so a
// flood ends when its window does. Invalid requests are admitted first and
// counted like any other: an agent cannot probe the registry for free.
func (s *state) admit(now time.Time, sessionID, workspaceID string) (retry time.Duration, ok bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	sess := within(s.sessions[sessionID], now)
	ws := within(s.workspaces[workspaceID], now)
	if len(sess) >= SessionLimit {
		return sess[0].Add(RateWindow).Sub(now), false
	}
	if len(ws) >= WorkspaceLimit {
		return ws[0].Add(RateWindow).Sub(now), false
	}
	s.sessions[sessionID] = append(sess[:len(sess):len(sess)], now)
	s.workspaces[workspaceID] = append(ws[:len(ws):len(ws)], now)
	if len(s.sessions) > sweepAbove || len(s.workspaces) > sweepAbove {
		s.sweepWindows(now)
	}
	return 0, true
}

func (s *state) sweepWindows(now time.Time) {
	for _, m := range []map[string][]time.Time{s.sessions, s.workspaces} {
		for k, v := range m {
			if len(within(v, now)) == 0 {
				delete(m, k)
			}
		}
	}
}

// mute silences one screen for one session for MuteDuration.
func (s *state) mute(now time.Time, sessionID, screen string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.mutes[pairKey{sessionID, screen}] = now.Add(MuteDuration)
	if len(s.mutes) > sweepAbove {
		for k, until := range s.mutes {
			if !until.After(now) {
				delete(s.mutes, k)
			}
		}
	}
}

func (s *state) muted(now time.Time, sessionID, screen string) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	until, ok := s.mutes[pairKey{sessionID, screen}]
	if ok && !until.After(now) {
		delete(s.mutes, pairKey{sessionID, screen})
		return false
	}
	return ok
}

// remember records the item a session opened on a screen; a later prefill of
// that session validates against it (UIA-15).
func (s *state) remember(now time.Time, sessionID, screen, itemID string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	key := pairKey{sessionID, screen}
	if itemID == "" {
		delete(s.opened, key)
		return
	}
	s.opened[key] = openedItem{itemID: itemID, at: now}
	if len(s.opened) > sweepAbove {
		for k, v := range s.opened {
			if now.Sub(v.at) >= OpenedMemory {
				delete(s.opened, k)
			}
		}
	}
}

func (s *state) lastOpened(now time.Time, sessionID, screen string) string {
	s.mu.Lock()
	defer s.mu.Unlock()
	v, ok := s.opened[pairKey{sessionID, screen}]
	if !ok || now.Sub(v.at) >= OpenedMemory {
		return ""
	}
	return v.itemID
}
