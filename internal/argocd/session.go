package argocd

import (
	"context"
	"encoding/json"
	"net/http"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/vault"
)

const (
	// maxLoginFailures is how many failed logins in a row stop the automatic
	// ones (ARGO-17).
	maxLoginFailures = 3
	// backoffBase doubles with each failed login, up to maxBackoff.
	backoffBase = 2 * time.Second
	maxBackoff  = 30 * time.Second
)

// session is the live state of one profile. Its fields are guarded by the
// service's memMu; loginMu serializes the logins of one profile. gen changes
// whenever the session is ended (sign out, delete, lock), so the result of a
// login that started before is ignored.
type session struct {
	id       string
	loginMu  sync.Mutex
	gen      uint64
	state    State
	reason   Reason
	token    redact.Secret
	exp      time.Time
	errCode  errcode.Code
	failures int
	// stale marks a session whose token the server rejected; the next request
	// logs in again, within the failure and backoff limits.
	stale     bool
	notBefore time.Time
}

type inflightCall struct {
	profileID string
	cancel    context.CancelFunc
}

func (s *Service) sessionFor(id string) *session {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	sess, ok := s.sessions[id]
	if !ok {
		sess = &session{id: id, state: StateDisconnected}
		s.sessions[id] = sess
	}
	return sess
}

func (s *Service) genOf(sess *session) uint64 {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	return sess.gen
}

// track returns a context that a vault lock, a sign out or a delete of the
// profile cancels, and the function that releases it.
func (s *Service) track(ctx context.Context, profileID string) (context.Context, func()) {
	ctx, cancel := context.WithCancel(ctx)
	s.memMu.Lock()
	s.seq++
	n := s.seq
	s.inflight[n] = inflightCall{profileID: profileID, cancel: cancel}
	s.memMu.Unlock()
	return ctx, func() {
		s.memMu.Lock()
		delete(s.inflight, n)
		s.memMu.Unlock()
		cancel()
	}
}

func (s *Service) cancelCalls(profileID string) {
	s.memMu.Lock()
	cancels := make([]context.CancelFunc, 0, len(s.inflight))
	for _, c := range s.inflight {
		if profileID == "" || c.profileID == profileID {
			cancels = append(cancels, c.cancel)
		}
	}
	s.memMu.Unlock()
	for _, c := range cancels {
		c()
	}
}

// resetSession ends a session; memMu is held. It bumps gen first, so a login
// that finishes after this ignores its result.
func (s *Service) resetSession(sess *session) {
	sess.gen++
	sess.token, sess.exp, sess.stale = redact.Secret{}, time.Time{}, false
	sess.state, sess.reason, sess.errCode, sess.failures, sess.notBefore = StateDisconnected, ReasonNone, "", 0, time.Time{}
}

// wipe drops every token and every secret held in RAM and cancels the calls in
// flight. A vault lock runs it; it only cancels and never blocks.
func (s *Service) wipe() {
	s.memMu.Lock()
	for id, b := range s.memory {
		clear(b)
		delete(s.memory, id)
	}
	for id, b := range s.provided {
		clear(b)
		delete(s.provided, id)
	}
	for _, sess := range s.sessions {
		s.resetSession(sess)
	}
	s.red.Reset()
	s.memMu.Unlock()
	s.cancelCalls("")
}

// dropSession ends the session of one profile: token gone, redactor values
// removed, calls canceled. Secrets kept for the next login stay.
func (s *Service) dropSession(id string) {
	s.memMu.Lock()
	if sess, ok := s.sessions[id]; ok {
		s.resetSession(sess)
	}
	s.red.ForgetKind(id, kindToken)
	s.red.ForgetKind(id, kindLogin)
	s.memMu.Unlock()
	s.cancelCalls(id)
}

// removeSession ends the session of a deleted profile and forgets its entry.
func (s *Service) removeSession(id string) {
	s.dropSession(id)
	s.memMu.Lock()
	delete(s.sessions, id)
	s.memMu.Unlock()
}

func (s *Service) dropMemory(id string) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	clear(s.memory[id])
	delete(s.memory, id)
	s.red.ForgetKind(id, kindMemory)
}

func (s *Service) dropProvided(id string) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	clear(s.provided[id])
	delete(s.provided, id)
	s.red.ForgetKind(id, kindProvided)
}

// setMemory keeps a copy of value for id. If the vault changed state since snap
// was taken the copy is dropped again, so no secret outlives a lock.
func (s *Service) setMemory(id string, value []byte, snap vault.Snapshot) {
	s.memMu.Lock()
	clear(s.memory[id])
	s.memory[id] = append([]byte(nil), value...)
	s.red.Learn(id, kindMemory, redact.NewSecret(string(value)))
	s.memMu.Unlock()
	if s.vault.Snapshot() != snap {
		s.dropMemory(id)
	}
}

// secretFor returns the password or token of a profile by its save mode. ok is
// false when there is none. A provided secret is taken once.
func (s *Service) secretFor(ctx context.Context, p *Profile, b *body, takeProvided bool) (redact.Secret, bool, error) {
	switch p.SaveMode {
	case SaveForever:
		if b.SecretRef == "" {
			return redact.Secret{}, false, nil
		}
		raw, err := s.secrets.ReadSecret(ctx, b.SecretRef)
		if err != nil {
			return redact.Secret{}, false, errcode.New(errcode.CodeOf(err), "read argocd secret failed")
		}
		defer clear(raw)
		return redact.NewSecret(string(raw)), true, nil
	case SaveUntilRestart:
		s.memMu.Lock()
		defer s.memMu.Unlock()
		v, ok := s.memory[p.ID]
		return redact.NewSecret(string(v)), ok, nil
	case SaveNever:
		if !takeProvided {
			return redact.Secret{}, false, nil
		}
		s.memMu.Lock()
		defer s.memMu.Unlock()
		v, ok := s.provided[p.ID]
		secret := redact.NewSecret(string(v))
		clear(v)
		delete(s.provided, p.ID)
		s.red.ForgetKind(p.ID, kindProvided)
		return secret, ok, nil
	}
	return redact.Secret{}, false, nil
}

func (s *Service) client(p *Profile) *client {
	return newClient(p.BaseURL, p.TLSInsecure, s.roots, s.red, s.log, s.clk)
}

// setState records a state under memMu, unless the session was ended since gen.
func (s *Service) setState(sess *session, gen uint64, st State, reason Reason, code errcode.Code) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	if sess.gen != gen {
		return
	}
	sess.state, sess.reason, sess.errCode = st, reason, code
}

// errSessionEnded is what a login reports when a sign out, a delete or a vault
// lock ended its session while it ran.
func errSessionEnded() error {
	return errcode.New(errcode.Canceled, "the session was ended while logging in")
}

// connected stores a fresh token, unless the session was ended since gen or the
// vault changed since snap.
func (s *Service) connected(sess *session, token redact.Secret, snap vault.Snapshot, gen uint64) error {
	s.memMu.Lock()
	if sess.gen != gen {
		s.memMu.Unlock()
		return errSessionEnded()
	}
	sess.token, sess.exp, sess.stale = token, jwtExpiry(token), false
	sess.state, sess.reason, sess.errCode, sess.failures, sess.notBefore = StateConnected, ReasonNone, "", 0, time.Time{}
	s.red.Learn(sess.id, kindToken, token)
	s.memMu.Unlock()
	if s.vault.Snapshot() != snap {
		s.dropSession(sess.id)
		return errcode.New(errcode.FailedPrecondition, "vault is locked")
	}
	return nil
}

// authRequired is the typed error for a session that needs the user.
func authRequired(reason Reason) error {
	switch reason {
	case ReasonSecretNeeded:
		return errcode.New(errcode.ArgoCDAuthRequired, "a password or token is needed: provide it, then connect")
	case ReasonTooManyFailures:
		return errcode.New(errcode.ArgoCDAuthRequired, "logins failed repeatedly: connect again to retry")
	case ReasonSessionExpired:
		return errcode.New(errcode.ArgoCDAuthRequired, "the session expired: connect again")
	case ReasonNone, ReasonLoginNeeded:
	}
	return errcode.New(errcode.ArgoCDAuthRequired, "the profile is not connected")
}

// beginAttempt starts an explicit login: it refuses one that comes before the
// delay left by the last failures, and returns the generation to check later.
// gen0 is the generation read before the profile was loaded: if the session was
// ended since, the profile and secret may belong to another connection.
func (s *Service) beginAttempt(sess *session, gen0 uint64) (uint64, error) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	if sess.gen != gen0 {
		return 0, errSessionEnded()
	}
	if s.clk.Now().Before(sess.notBefore) {
		return 0, errcode.New(errcode.ArgoCDAuthFailed, "the last login failed; wait a moment before connecting again")
	}
	sess.state, sess.reason, sess.errCode = StateAuthenticating, ReasonNone, ""
	return sess.gen, nil
}

// Connect logs a local or api_token profile in. Failed logins count like failed
// automatic ones and leave a short delay before the next explicit attempt, so a
// wrong password cannot be tried in a tight loop; waiting out the delay always
// allows another try (ARGO-17).
func (s *Service) Connect(ctx context.Context, id, workspaceID string) (AuthStatus, error) {
	snap, err := s.requireUnlocked()
	if err != nil {
		return AuthStatus{}, err
	}
	// The generation is read before the profile, so a Save that moves the
	// endpoint after the load is seen as a changed generation.
	sess := s.sessionFor(id)
	gen0 := s.genOf(sess)
	p, b, err := s.load(ctx, id, workspaceID)
	if err != nil {
		return AuthStatus{}, err
	}
	if s.afterLoad != nil {
		s.afterLoad()
	}
	sess.loginMu.Lock()
	defer sess.loginMu.Unlock()
	ctx, done := s.track(ctx, id)
	defer done()
	gen, err := s.beginAttempt(sess, gen0)
	if err != nil {
		return s.status(sess), err
	}
	if s.beforeSecret != nil {
		s.beforeSecret()
	}
	secret, ok, err := s.secretFor(ctx, &p, &b, true)
	if err != nil {
		s.setState(sess, gen, StateError, ReasonNone, errcode.CodeOf(err))
		return s.status(sess), err
	}
	if !ok {
		s.setState(sess, gen, StateAuthRequired, ReasonSecretNeeded, "")
		return s.status(sess), authRequired(ReasonSecretNeeded)
	}
	if s.genOf(sess) != gen {
		return s.status(sess), errSessionEnded()
	}
	token, err := s.authenticate(ctx, &p, secret)
	if err != nil {
		s.failLogin(sess, gen, err)
		return s.status(sess), err
	}
	if err := s.connected(sess, token, snap, gen); err != nil {
		return s.status(sess), err
	}
	return s.status(sess), nil
}

// authenticate turns the stored secret into a token the server accepts.
func (s *Service) authenticate(ctx context.Context, p *Profile, secret redact.Secret) (redact.Secret, error) {
	// The secret is known to the redactor while it is in use, so an error or a
	// debug line that echoes it is masked.
	s.red.Learn(p.ID, kindLogin, secret)
	defer s.red.ForgetKind(p.ID, kindLogin)
	c := s.client(p)
	if p.AuthMode == AuthLocal {
		return c.login(ctx, p.Username, secret)
	}
	status, data, err := c.do(ctx, http.MethodGet, EndpointUserinfo.path(), nil, secret)
	if err != nil {
		return redact.Secret{}, err
	}
	var info struct {
		LoggedIn bool `json:"loggedIn"`
	}
	if status != http.StatusOK || json.Unmarshal(data, &info) != nil || !info.LoggedIn {
		return redact.Secret{}, errcode.New(errcode.ArgoCDAuthFailed, "the server did not accept the token")
	}
	return secret, nil
}

// failLogin records the outcome of a failed explicit login: a refusal counts,
// asks for a new login and delays the next attempt; anything else is an error
// state. A login of a session that was ended meanwhile changes nothing.
func (s *Service) failLogin(sess *session, gen uint64, err error) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	if sess.gen != gen {
		return
	}
	if errcode.CodeOf(err) != errcode.ArgoCDAuthFailed {
		sess.state, sess.reason, sess.errCode = StateError, ReasonNone, errcode.CodeOf(err)
		return
	}
	sess.failures++
	sess.notBefore = s.clk.Now().Add(backoff(sess.failures))
	sess.state, sess.reason, sess.errCode = StateAuthRequired, ReasonLoginNeeded, errcode.ArgoCDAuthFailed
	if sess.failures >= maxLoginFailures {
		sess.reason = ReasonTooManyFailures
	}
}

func (s *Service) status(sess *session) AuthStatus {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	return AuthStatus{State: sess.state, Reason: sess.reason, ExpiresAt: sess.exp, ErrorCode: string(sess.errCode)}
}

// GetAuthStatus reports the session state of a profile. It works while the
// vault is locked: every profile is then disconnected.
func (s *Service) GetAuthStatus(ctx context.Context, id, workspaceID string) (AuthStatus, error) {
	r, err := loadVisible(ctx, s.db, id, workspaceID)
	if err != nil {
		return AuthStatus{}, err
	}
	return s.status(s.sessionFor(r.id)), nil
}

// SignOut ends the session of a profile: the token, the UNTIL_RESTART secret and
// the provided secret are dropped, the redactor forgets them and any call in
// flight is canceled. A secret in the secret store stays.
func (s *Service) SignOut(ctx context.Context, id, workspaceID string) error {
	r, err := loadVisible(ctx, s.db, id, workspaceID)
	if err != nil {
		return err
	}
	s.dropSession(r.id)
	s.dropMemory(r.id)
	s.dropProvided(r.id)
	return nil
}

// backoff is how long a login waits after its nth failure in a row.
func backoff(failures int) time.Duration {
	if failures > 4 {
		return maxBackoff
	}
	return min(backoffBase<<(failures-1), maxBackoff)
}
