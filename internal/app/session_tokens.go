package app

import (
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"sync"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// PrincipalSession is the principal of a connection that presented a session
// token (host-api §7). It is never a local principal.
const PrincipalSession = "session"

// sessionTokenBytes is the token's entropy: 256 bits.
const sessionTokenBytes = 32

// bindingIdentity is the vendor and workspace a binding was minted from.
// It sits behind one pointer on SessionBinding so the binding stays small
// enough to pass by value everywhere.
type bindingIdentity struct {
	Vendor      string
	WorkspaceID string
}

// SessionBinding is what a session token opens: the Fugue MCP tools of one
// vendor session in one role, and nothing else (HA-06). The hash ties the
// binding to the token it came from, so a revoked or replaced token ends
// every connection that attached with it. The identity is the token's
// vendor and workspace: a binding minted for an in-flight spawn (FUG-194)
// carries them because the session record reaches the store only after the
// handshake that spawned the bridge completes, and the bridge's first
// tools/list and initialize land inside that window.
type SessionBinding struct {
	SessionID string
	Role      string
	identity  *bindingIdentity
	hash      [sha256.Size]byte
}

// Vendor returns the vendor the binding was minted with, or "" when the
// binding was minted outside a spawn and the session record decides.
func (b SessionBinding) Vendor() string {
	if b.identity == nil {
		return ""
	}
	return b.identity.Vendor
}

// WorkspaceID returns the workspace the binding was minted for, or "" when
// the binding was minted outside a spawn and the session record decides.
func (b SessionBinding) WorkspaceID() string {
	if b.identity == nil {
		return ""
	}
	return b.identity.WorkspaceID
}

// sessionTokens holds the live session tokens, by hash only: the clear token
// exists in the vendor process's environment and nowhere in the host after
// spawn. One token is live per session; pending tokens wait until spawn
// succeeds before replacing the session's binding.
type sessionTokens struct {
	random   ids.Random
	closedCh chan struct{}

	mu        sync.Mutex
	bySession map[string]SessionBinding
	pending   map[[sha256.Size]byte]SessionBinding
	revokers  map[[sha256.Size]byte]chan struct{}
}

func newSessionTokens(random ids.Random) *sessionTokens {
	if random == nil {
		random = ids.CryptoRandom{}
	}
	closed := make(chan struct{})
	close(closed)
	return &sessionTokens{
		random:    random,
		closedCh:  closed,
		bySession: map[string]SessionBinding{},
		pending:   map[[sha256.Size]byte]SessionBinding{},
		revokers:  map[[sha256.Size]byte]chan struct{}{},
	}
}

func (t *sessionTokens) closeRevokerLocked(hash [sha256.Size]byte) {
	if ch, ok := t.revokers[hash]; ok {
		delete(t.revokers, hash)
		close(ch)
	}
}

func (t *sessionTokens) mintBinding(sessionID, role, vendorName, workspaceID string) (redact.Secret, SessionBinding, error) {
	if sessionID == "" || role == "" {
		return redact.Secret{}, SessionBinding{}, errcode.New(errcode.InvalidArgument, "a session token needs a session and a role")
	}
	raw := make([]byte, sessionTokenBytes)
	if err := t.random.Read(raw); err != nil {
		return redact.Secret{}, SessionBinding{}, errcode.Wrap(errcode.Internal, "mint the session token", err)
	}
	token := base64.RawURLEncoding.EncodeToString(raw)
	var identity *bindingIdentity
	if vendorName != "" || workspaceID != "" {
		identity = &bindingIdentity{Vendor: vendorName, WorkspaceID: workspaceID}
	}
	return redact.NewSecret(token), SessionBinding{
		SessionID: sessionID, Role: role, identity: identity,
		hash: sha256.Sum256([]byte(token)),
	}, nil
}

// mint creates the token of one session and role and returns it for the
// spawn environment. The caller never logs, stores or formats it. The
// binding resolves its vendor and workspace from the session record: it is
// minted for a session the store already holds, and only mintPending serves
// the pre-commit spawn window (FUG-194).
func (t *sessionTokens) mint(sessionID, role string) (redact.Secret, error) {
	secret, binding, err := t.mintBinding(sessionID, role, "", "")
	if err != nil {
		return redact.Secret{}, err
	}
	t.mu.Lock()
	if old, ok := t.bySession[sessionID]; ok {
		t.closeRevokerLocked(old.hash)
	}
	t.bySession[sessionID] = binding
	t.revokers[binding.hash] = make(chan struct{})
	t.mu.Unlock()
	return secret, nil
}

// mintPending creates a token for the in-flight spawn of the session record
// info without overwriting any existing live binding for it until commit is
// called. The binding carries the record's vendor and workspace so the MCP
// bridge serves tools/list and initialize deterministically before the row
// commits (FUG-194).
func (t *sessionTokens) mintPending(info *vendorstore.Session) (redact.Secret, SessionBinding, error) {
	secret, binding, err := t.mintBinding(info.ID, info.Role, info.Vendor, info.WorkspaceID)
	if err != nil {
		return redact.Secret{}, SessionBinding{}, err
	}
	t.mu.Lock()
	t.pending[binding.hash] = binding
	t.revokers[binding.hash] = make(chan struct{})
	t.mu.Unlock()
	return secret, binding, nil
}

// commit promotes a pending token to be the session's active binding, unless
// the session already ended or the token was discarded.
func (t *sessionTokens) commit(binding SessionBinding) {
	t.mu.Lock()
	if _, ok := t.pending[binding.hash]; ok {
		delete(t.pending, binding.hash)
		if old, had := t.bySession[binding.SessionID]; had && subtle.ConstantTimeCompare(old.hash[:], binding.hash[:]) != 1 {
			t.closeRevokerLocked(old.hash)
		}
		t.bySession[binding.SessionID] = binding
	}
	t.mu.Unlock()
}

// discard revokes only the specific token minted by a failed spawn, leaving any
// other live binding for the same session untouched.
func (t *sessionTokens) discard(binding SessionBinding) {
	t.mu.Lock()
	delete(t.pending, binding.hash)
	t.closeRevokerLocked(binding.hash)
	if current, ok := t.bySession[binding.SessionID]; ok && subtle.ConstantTimeCompare(current.hash[:], binding.hash[:]) == 1 {
		delete(t.bySession, binding.SessionID)
	}
	t.mu.Unlock()
}

// verify returns the binding of a presented token. Every live and pending hash
// is compared in constant time and the loop never stops early, so timing tells
// a caller nothing about a near match.
func (t *sessionTokens) verify(token string) (SessionBinding, bool) {
	presented := sha256.Sum256([]byte(token))
	t.mu.Lock()
	defer t.mu.Unlock()
	var found SessionBinding
	matched := 0
	for id := range t.bySession {
		binding := t.bySession[id]
		if subtle.ConstantTimeCompare(presented[:], binding.hash[:]) == 1 {
			found = binding
			matched = 1
		}
	}
	for hash := range t.pending {
		binding := t.pending[hash]
		if subtle.ConstantTimeCompare(presented[:], binding.hash[:]) == 1 {
			found = binding
			matched = 1
		}
	}
	return found, matched == 1
}

// liveSession reports whether the session still holds a live token. A
// session that is ending loses its token in endSession before the
// pending-proposal cancel runs (Q-104), so this is the visible signal a
// propose can re-check under its own lock even before the session row closes.
func (t *sessionTokens) liveSession(sessionID string) bool {
	t.mu.Lock()
	defer t.mu.Unlock()
	if current, ok := t.bySession[sessionID]; ok {
		return t.liveLocked(current)
	}
	for _, b := range t.pending {
		if b.SessionID == sessionID {
			return t.liveLocked(b)
		}
	}
	return false
}

// live reports whether the binding's token is still the session's token.
func (t *sessionTokens) live(binding SessionBinding) bool {
	if binding.SessionID == "" || binding.Role == "" {
		return false
	}
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.liveLocked(binding)
}

func (t *sessionTokens) bindingFor(sessionID string) (SessionBinding, bool) {
	if sessionID == "" {
		return SessionBinding{}, false
	}
	t.mu.Lock()
	defer t.mu.Unlock()
	if current, ok := t.bySession[sessionID]; ok {
		return current, true
	}
	for _, b := range t.pending {
		if b.SessionID == sessionID {
			return b, true
		}
	}
	return SessionBinding{}, false
}

func (t *sessionTokens) liveLocked(binding SessionBinding) bool {
	if binding.SessionID == "" || binding.Role == "" {
		return false
	}
	if current, ok := t.bySession[binding.SessionID]; ok && current.Role == binding.Role &&
		subtle.ConstantTimeCompare(current.hash[:], binding.hash[:]) == 1 {
		return true
	}
	pend, ok := t.pending[binding.hash]
	return ok && pend.SessionID == binding.SessionID && pend.Role == binding.Role
}

// watch returns a channel that is closed when binding's token is revoked,
// replaced or discarded. If binding is already dead, a closed channel is returned.
func (t *sessionTokens) watch(binding SessionBinding) <-chan struct{} {
	t.mu.Lock()
	defer t.mu.Unlock()
	if !t.liveLocked(binding) {
		return t.closedCh
	}
	if ch, ok := t.revokers[binding.hash]; ok {
		return ch
	}
	return t.closedCh
}

// revoke ends the session's token: on close, on purge and on actor exit.
func (t *sessionTokens) revoke(sessionID string) {
	t.mu.Lock()
	if current, ok := t.bySession[sessionID]; ok {
		delete(t.bySession, sessionID)
		t.closeRevokerLocked(current.hash)
	}
	for hash, binding := range t.pending {
		if binding.SessionID == sessionID {
			delete(t.pending, hash)
			t.closeRevokerLocked(hash)
		}
	}
	t.mu.Unlock()
}

// revokeAll ends every token when the host stops.
func (t *sessionTokens) revokeAll() {
	t.mu.Lock()
	clear(t.bySession)
	clear(t.pending)
	for hash := range t.revokers {
		t.closeRevokerLocked(hash)
	}
	t.mu.Unlock()
}
