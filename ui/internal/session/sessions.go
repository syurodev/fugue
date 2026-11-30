package session

import (
	"encoding/json"
	"errors"
	"fmt"

	"github.com/syurodev/fugue/pkg/client"
)

// The vendor-sessions topic's event types and payload shapes. The host writes
// identity and state only (Q-58 A); a created event carries no vendor or
// timestamps, so the sidebar learns them from the next list read.
const (
	EventSessionCreated      = "vendor_session.created"
	EventSessionStateChanged = "vendor_session.state_changed"
)

// sessionView is one session in the host's snapshot payload.
type sessionView struct {
	SessionID     string `json:"session_id"`
	Vendor        string `json:"vendor"`
	State         string `json:"state"`
	WaitingReason string `json:"waiting_reason,omitempty"`
	CreatedAt     string `json:"created_at"`
	UpdatedAt     string `json:"updated_at"`
	WorkspaceID   string `json:"workspace_id,omitempty"`
	Model         string `json:"model,omitempty"`
	Effort        string `json:"effort,omitempty"`
	RootName      string `json:"root_name,omitempty"`
	// PermissionMode is the mode the vendor reported as in effect; the
	// available list is what a vendor with a per-session list advertised.
	PermissionMode           string   `json:"permission_mode,omitempty"`
	AvailablePermissionModes []string `json:"available_permission_modes,omitempty"`
}

// sessionsSnapshot is the topic's snapshot payload.
type sessionsSnapshot struct {
	Sessions []sessionView `json:"sessions"`
}

// sessionChange is one created or state-changed event payload.
type sessionChange struct {
	SessionID        string `json:"session_id"`
	State            string `json:"state"`
	WaitingReason    string `json:"waiting_reason,omitempty"`
	CommandsRevision int64  `json:"commands_revision"`
	PermissionMode   string `json:"permission_mode,omitempty"`
}

// errUnknownSessionEvent is the static cause behind an event type the
// vendor-sessions topic does not define; it is wrapped, never constructed,
// at the call site.
var errUnknownSessionEvent = errors.New("unknown session event type")

// Session is one sidebar row: a vendor session's identity and state.
type Session struct {
	ID, Vendor, State, WaitingReason, CreatedAt, UpdatedAt string
	// WorkspaceID names the workspace the session is bound to (Q-57); a
	// created event does not carry it, the list and snapshot reads do.
	WorkspaceID string
	// Model, Effort and RootName record the session's profile and root name.
	Model, Effort, RootName string
	// PermissionMode is the mode the vendor reported as in effect, in its own
	// name; empty until it reports one. AvailablePermissionModes is the modes
	// this session offers when the vendor lists them per session (agy); empty
	// means the vendor capability's whole list.
	PermissionMode           string
	AvailablePermissionModes []string
	// CommandsRevision is the session's slash-command revision the last
	// state change carried; the composer re-reads the commands when it
	// advances (vendor-runtime §9). The snapshot and list reads carry none.
	CommandsRevision uint64
}

// Sidebar is the session-list model: the sessions the vendor-sessions topic
// reports, in list order. It changes only on the window goroutine.
type Sidebar struct {
	byID  map[string]*Session
	order []string
}

// NewSidebar builds an empty sidebar.
func NewSidebar() *Sidebar {
	return &Sidebar{byID: map[string]*Session{}}
}

// ApplySnapshot replaces the list with the snapshot payload's sessions. A
// payload the host did not write is an error the caller surfaces.
func (s *Sidebar) ApplySnapshot(payload []byte) error {
	var snap sessionsSnapshot
	if err := json.Unmarshal(payload, &snap); err != nil {
		return fmt.Errorf("decode the session snapshot: %w", err)
	}
	byID := make(map[string]*Session, len(snap.Sessions))
	order := make([]string, 0, len(snap.Sessions))
	for i := range snap.Sessions {
		v := &snap.Sessions[i]
		byID[v.SessionID] = &Session{
			ID: v.SessionID, Vendor: v.Vendor, State: v.State,
			WaitingReason: v.WaitingReason, CreatedAt: v.CreatedAt, UpdatedAt: v.UpdatedAt,
			WorkspaceID: v.WorkspaceID, Model: v.Model, Effort: v.Effort, RootName: v.RootName,
			PermissionMode: v.PermissionMode, AvailablePermissionModes: v.AvailablePermissionModes,
		}
		order = append(order, v.SessionID)
	}
	s.byID, s.order = byID, order
	return nil
}

// ApplyList replaces the list with a ListSessions read, which names the
// vendor and timestamps a created event on its own does not carry.
func (s *Sidebar) ApplyList(list client.SessionList) {
	byID := make(map[string]*Session, len(list.Sessions))
	order := make([]string, 0, len(list.Sessions))
	for i := range list.Sessions {
		v := &list.Sessions[i]
		byID[v.ID] = &Session{
			ID: v.ID, Vendor: v.Vendor, State: v.State,
			WaitingReason: v.WaitingReason, CreatedAt: v.CreatedAt, UpdatedAt: v.UpdatedAt,
			WorkspaceID: v.WorkspaceID, Model: v.Model, Effort: v.Effort, RootName: v.RootName,
			PermissionMode: v.PermissionMode, AvailablePermissionModes: v.AvailablePermissionModes,
		}
		order = append(order, v.ID)
	}
	s.byID, s.order = byID, order
}

// ApplyEvent applies one created or state-changed event. A created session
// starts with its state only; a state change updates an existing session and
// ignores a session the list has not seen — the next snapshot or list read
// names it.
func (s *Sidebar) ApplyEvent(eventType string, payload []byte) error {
	var change sessionChange
	if err := json.Unmarshal(payload, &change); err != nil {
		return fmt.Errorf("decode the session event: %w", err)
	}
	switch eventType {
	case EventSessionCreated:
		if _, ok := s.byID[change.SessionID]; ok {
			return nil
		}
		s.byID[change.SessionID] = &Session{ID: change.SessionID, State: change.State, WaitingReason: change.WaitingReason}
		s.order = append(s.order, change.SessionID)
	case EventSessionStateChanged:
		if existing, ok := s.byID[change.SessionID]; ok {
			existing.State = change.State
			existing.WaitingReason = change.WaitingReason
			existing.CommandsRevision = uint64(max(change.CommandsRevision, 0))
			if change.PermissionMode != "" {
				existing.PermissionMode = change.PermissionMode
			}
		}
	default:
		return fmt.Errorf("%w: %q", errUnknownSessionEvent, eventType)
	}
	return nil
}

// SetPermissionMode records the mode the vendor reported for a session, from a
// confirmed set-mode answer. An empty mode changes nothing.
func (s *Sidebar) SetPermissionMode(id, mode string) {
	if cur, ok := s.byID[id]; ok && mode != "" {
		cur.PermissionMode = mode
	}
}

// List returns the sessions in list order.
func (s *Sidebar) List() []Session {
	out := make([]Session, 0, len(s.order))
	for _, id := range s.order {
		if session, ok := s.byID[id]; ok {
			out = append(out, *session)
		}
	}
	return out
}

// Lookup returns one session of the list.
func (s *Sidebar) Lookup(id string) (Session, bool) {
	session, ok := s.byID[id]
	if !ok {
		return Session{}, false
	}
	return *session, true
}

// Upsert inserts one session in the sidebar immediately (for example when
// StartSession returns before the created topic frame arrives). A session the
// sidebar already holds only takes the identity fields the caller knows: its
// state, waiting reason and commands revision come from topic events that may
// be newer than the start result.
func (s *Sidebar) Upsert(sess *Session) {
	if sess == nil || sess.ID == "" {
		return
	}
	cur, ok := s.byID[sess.ID]
	if !ok {
		s.order = append(s.order, sess.ID)
		copySess := *sess
		s.byID[sess.ID] = &copySess
		return
	}
	for dst, src := range map[*string]string{
		&cur.Vendor: sess.Vendor, &cur.WorkspaceID: sess.WorkspaceID, &cur.Model: sess.Model,
		&cur.Effort: sess.Effort, &cur.RootName: sess.RootName,
		&cur.CreatedAt: sess.CreatedAt, &cur.UpdatedAt: sess.UpdatedAt,
		&cur.PermissionMode: modeIfUnset(cur.PermissionMode, sess.PermissionMode),
	} {
		if src != "" {
			*dst = src
		}
	}
}

// modeIfUnset keeps a mode the sidebar already holds: topic events may be newer
// than the start result a caller upserts.
func modeIfUnset(have, offered string) string {
	if have != "" {
		return ""
	}
	return offered
}
