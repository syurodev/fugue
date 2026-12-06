package app

// Relay bookkeeping shared by the vendor approval relays (VR-05): the
// operation digests, the replay tombstones that answer a retried vendor
// request without asking the user twice, and the recorder interface the
// relays write their ApprovalDecided events through. The Claude approval
// surface is the vendor's own can_use_tool control request (FUG-188); the
// bridge serves no approve tool.

import (
	"context"
	"crypto/sha256"
	"sync"

	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	approveUnavailableMessage   = "the approval request could not be completed"
	approveOptionAllow          = "allow"
	approveOptionDeny           = "deny"
	approveMaxTombstonesPerSess = 256
)

// approvalRecorder provides the session's active turn and single-writer event
// journal for recording ApprovalDecided outcomes.
type approvalRecorder interface {
	ActiveTurnID(ctx context.Context, sessionID string) (string, error)
	RecordEvent(ctx context.Context, sessionID string, event *vendorstore.Event) error
}

func approveArgsDigest(toolName, compactInput string) [sha256.Size]byte {
	h := sha256.New()
	_, _ = h.Write([]byte(toolName))
	_, _ = h.Write([]byte{0})
	_, _ = h.Write([]byte(compactInput))
	var digest [sha256.Size]byte
	copy(digest[:], h.Sum(nil))
	return digest
}

// canApproveNow reports whether a relay can still run for the binding: the
// session lives, the interaction owner is up and unlocked, and decisions can
// be recorded.
func (s *SessionToolService) canApproveNow(binding SessionBinding) bool {
	return s.tokens.live(binding) && s.interactions != nil && !s.interactions.IsVaultLocked() && s.recorder != nil
}

func (s *SessionToolService) endSession(sessionID string) {
	s.tombstones.clearSession(sessionID)
}

func (s *SessionToolService) endAllSessions() {
	s.tombstones.clearAll()
}

type approveTombstoneEntry struct {
	digest         [sha256.Size]byte
	allow          bool
	cancelled      bool
	secret         bool
	selectedOption string
	note           string
	answers        map[string][]string
}

type sessionApproveTombstone struct {
	order    []string
	entries  map[string]approveTombstoneEntry
	inFlight map[string]bool
}

type approveTombstones struct {
	mu       sync.Mutex
	sessions map[string]*sessionApproveTombstone
}

func newApproveTombstones() *approveTombstones {
	return &approveTombstones{sessions: make(map[string]*sessionApproveTombstone)}
}

func (t *approveTombstones) get(sessionID, opID string) (approveTombstoneEntry, bool) {
	t.mu.Lock()
	defer t.mu.Unlock()
	sess, ok := t.sessions[sessionID]
	if !ok {
		return approveTombstoneEntry{}, false
	}
	entry, ok := sess.entries[opID]
	return entry, ok
}

func (t *approveTombstones) putEntry(sessionID, opID string, entry *approveTombstoneEntry) {
	t.mu.Lock()
	defer t.mu.Unlock()
	sess, ok := t.sessions[sessionID]
	if !ok {
		sess = &sessionApproveTombstone{entries: make(map[string]approveTombstoneEntry)}
		t.sessions[sessionID] = sess
	}
	if _, exists := sess.entries[opID]; !exists {
		if len(sess.order) >= approveMaxTombstonesPerSess {
			oldest := sess.order[0]
			sess.order = sess.order[1:]
			delete(sess.entries, oldest)
		}
		sess.order = append(sess.order, opID)
	}
	sess.entries[opID] = *entry
}

func (t *approveTombstones) putCodex(sessionID, opID string, digest [sha256.Size]byte, allow bool, selectedOption string, answers map[string][]string) {
	t.putEntry(sessionID, opID, &approveTombstoneEntry{
		digest: digest, allow: allow, selectedOption: selectedOption, answers: cloneCodexAnswers(answers),
	})
}

func (t *approveTombstones) putCodexSecret(sessionID, opID string, digest [sha256.Size]byte) {
	t.putEntry(sessionID, opID, &approveTombstoneEntry{digest: digest, secret: true})
}

func (t *approveTombstones) putAgy(sessionID, opID string, digest [sha256.Size]byte, selectedOption string, allow, cancelled bool) {
	t.putEntry(sessionID, opID, &approveTombstoneEntry{
		digest: digest, allow: allow, cancelled: cancelled, selectedOption: selectedOption,
	})
}

func (t *approveTombstones) tryBeginInFlight(sessionID, opID string) bool {
	t.mu.Lock()
	defer t.mu.Unlock()
	sess, ok := t.sessions[sessionID]
	if !ok {
		sess = &sessionApproveTombstone{entries: make(map[string]approveTombstoneEntry), inFlight: make(map[string]bool)}
		t.sessions[sessionID] = sess
	}
	if sess.inFlight == nil {
		sess.inFlight = make(map[string]bool)
	}
	if sess.inFlight[opID] {
		return false
	}
	sess.inFlight[opID] = true
	return true
}

func (t *approveTombstones) finishInFlight(sessionID, opID string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if sess, ok := t.sessions[sessionID]; ok {
		delete(sess.inFlight, opID)
	}
}

func codexDecisionFromTombstone(entry *approveTombstoneEntry) vendor.Decision {
	if entry.cancelled {
		return vendor.Decision{Cancelled: true}
	}
	return vendor.Decision{
		Allow:   entry.allow,
		Message: entry.selectedOption,
		Answers: cloneCodexAnswers(entry.answers),
	}
}

func cloneCodexAnswers(answers map[string][]string) map[string][]string {
	if answers == nil {
		return nil
	}
	out := make(map[string][]string, len(answers))
	for k, vals := range answers {
		cloned := make([]string, len(vals))
		copy(cloned, vals)
		out[k] = cloned
	}
	return out
}

func (t *approveTombstones) clearSession(sessionID string) {
	t.mu.Lock()
	delete(t.sessions, sessionID)
	t.mu.Unlock()
}

func (t *approveTombstones) clearAll() {
	t.mu.Lock()
	clear(t.sessions)
	t.mu.Unlock()
}
