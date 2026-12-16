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
	// maxLoginFailures is how many failed re-logins in a row stop the automatic
	// ones (ARGO-17).
	maxLoginFailures = 3
	// backoffBase doubles with each failed re-login.
	backoffBase = 2 * time.Second
)

// session is the live state of one profile. Its fields are guarded by the
// service's memMu; loginMu serializes the logins of one profile.
type session struct {
	loginMu  sync.Mutex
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
		sess = &session{state: StateDisconnected}
		s.sessions[id] = sess
	}
	return sess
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
	for id, sess := range s.sessions {
		sess.token, sess.exp, sess.stale = redact.Secret{}, time.Time{}, false
		sess.state, sess.reason, sess.errCode, sess.failures = StateDisconnected, ReasonNone, "", 0
		s.red.Forget(id)
	}
	s.memMu.Unlock()
	s.cancelCalls("")
}

// dropSession ends the session of one profile: token gone, redactor values
// removed, calls canceled.
func (s *Service) dropSession(id string) {
	s.memMu.Lock()
	if sess, ok := s.sessions[id]; ok {
		sess.token, sess.exp, sess.stale = redact.Secret{}, time.Time{}, false
		sess.state, sess.reason, sess.errCode, sess.failures = StateDisconnected, ReasonNone, "", 0
	}
	s.red.Forget(id)
	s.memMu.Unlock()
	s.cancelCalls(id)
}

func (s *Service) dropMemory(id string) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	clear(s.memory[id])
	delete(s.memory, id)
}

func (s *Service) dropProvided(id string) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	clear(s.provided[id])
	delete(s.provided, id)
}

// setMemory keeps a copy of value for id. If the vault changed state since snap
// was taken the copy is dropped again, so no secret outlives a lock.
func (s *Service) setMemory(id string, value []byte, snap vault.Snapshot) {
	s.memMu.Lock()
	clear(s.memory[id])
	s.memory[id] = append([]byte(nil), value...)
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
		return secret, ok, nil
	}
	return redact.Secret{}, false, nil
}

func (s *Service) client(p *Profile) *client {
	return newClient(p.BaseURL, p.TLSInsecure, s.roots, s.red, s.log, s.clk)
}

// setState records a state under memMu.
func (s *Service) setState(sess *session, st State, reason Reason, code errcode.Code) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	sess.state, sess.reason, sess.errCode = st, reason, code
}

// connected stores a fresh token, unless the vault changed since snap.
func (s *Service) connected(id string, sess *session, token redact.Secret, snap vault.Snapshot) error {
	s.memMu.Lock()
	sess.token, sess.exp, sess.stale = token, jwtExpiry(token), false
	sess.state, sess.reason, sess.errCode, sess.failures, sess.notBefore = StateConnected, ReasonNone, "", 0, time.Time{}
	s.red.Learn(id, token)
	s.memMu.Unlock()
	if s.vault.Snapshot() != snap {
		s.dropSession(id)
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

// Connect logs a local or api_token profile in. An explicit Connect also clears
// the failure count that stopped the automatic re-logins (ARGO-17).
func (s *Service) Connect(ctx context.Context, id, workspaceID string) (AuthStatus, error) {
	snap, err := s.requireUnlocked()
	if err != nil {
		return AuthStatus{}, err
	}
	p, b, err := s.load(ctx, id, workspaceID)
	if err != nil {
		return AuthStatus{}, err
	}
	sess := s.sessionFor(id)
	sess.loginMu.Lock()
	defer sess.loginMu.Unlock()
	ctx, done := s.track(ctx, id)
	defer done()
	s.memMu.Lock()
	sess.failures, sess.notBefore = 0, time.Time{}
	s.memMu.Unlock()
	s.setState(sess, StateAuthenticating, ReasonNone, "")
	secret, ok, err := s.secretFor(ctx, &p, &b, true)
	if err != nil {
		s.setState(sess, StateError, ReasonNone, errcode.CodeOf(err))
		return s.status(sess), err
	}
	if !ok {
		s.setState(sess, StateAuthRequired, ReasonSecretNeeded, "")
		return s.status(sess), authRequired(ReasonSecretNeeded)
	}
	token, err := s.authenticate(ctx, &p, secret)
	if err != nil {
		s.resetKnown(id, sess)
		s.failLogin(sess, err)
		return s.status(sess), err
	}
	if err := s.connected(id, sess, token, snap); err != nil {
		return s.status(sess), err
	}
	return s.status(sess), nil
}

// authenticate turns the stored secret into a token the server accepts.
func (s *Service) authenticate(ctx context.Context, p *Profile, secret redact.Secret) (redact.Secret, error) {
	// The secret is known to the redactor while it is in use, so an error or a
	// debug line that echoes it is masked.
	s.red.Learn(p.ID, secret)
	c := s.client(p)
	if p.AuthMode == AuthLocal {
		return c.login(ctx, p.Username, secret)
	}
	status, data, err := c.do(ctx, http.MethodGet, string(EndpointUserinfo), nil, secret)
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

// failLogin records the outcome of a failed Connect: a refusal asks for a new
// login, anything else is an error state.
func (s *Service) failLogin(sess *session, err error) {
	if errcode.CodeOf(err) == errcode.ArgoCDAuthFailed {
		s.setState(sess, StateAuthRequired, ReasonLoginNeeded, errcode.ArgoCDAuthFailed)
		return
	}
	s.setState(sess, StateError, ReasonNone, errcode.CodeOf(err))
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

// backoff is how long a re-login waits after its nth failure in a row.
func backoff(failures int) time.Duration { return backoffBase << (failures - 1) }

// Request calls one ArgoCD endpoint with the profile's token and returns the
// body. A 401 logs a local profile in again once and retries once; an api_token
// profile goes to auth_required (ARGO-17).
func (s *Service) Request(ctx context.Context, id, workspaceID string, ep Endpoint) ([]byte, error) {
	p, b, err := s.load(ctx, id, workspaceID)
	if err != nil {
		return nil, err
	}
	sess := s.sessionFor(id)
	token, ok := s.liveToken(sess)
	if !ok {
		if err = s.retryGate(sess); err != nil {
			return nil, err
		}
		if err = s.relogin(ctx, &p, &b, sess, redact.Secret{}); err != nil {
			return nil, err
		}
		token, _ = s.liveToken(sess)
	}
	status, data, err := s.call(ctx, &p, ep, token)
	if err != nil {
		return nil, err
	}
	if status == http.StatusUnauthorized {
		status, data, err = s.retryAfterRejection(ctx, &p, &b, sess, ep, token)
		if err != nil {
			return nil, err
		}
	}
	if status != http.StatusOK {
		return nil, errcode.New(errcode.ArgoCDRequestFailed, "the server did not answer 200")
	}
	return data, nil
}

// retryAfterRejection logs in again once after a 401 and repeats the call once.
func (s *Service) retryAfterRejection(ctx context.Context, p *Profile, b *body, sess *session, ep Endpoint, rejected redact.Secret) (int, []byte, error) {
	if err := s.relogin(ctx, p, b, sess, rejected); err != nil {
		return 0, nil, err
	}
	fresh, _ := s.liveToken(sess)
	status, data, err := s.call(ctx, p, ep, fresh)
	if err != nil {
		return 0, nil, err
	}
	if status == http.StatusUnauthorized {
		s.rejected(sess)
		return 0, nil, errcode.New(errcode.ArgoCDAuthFailed, "the server rejected the new token")
	}
	return status, data, nil
}

func (s *Service) call(ctx context.Context, p *Profile, ep Endpoint, token redact.Secret) (int, []byte, error) {
	ctx, done := s.track(ctx, p.ID)
	defer done()
	return s.client(p).do(ctx, http.MethodGet, string(ep), nil, token)
}

func (s *Service) liveToken(sess *session) (redact.Secret, bool) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	return sess.token, sess.state == StateConnected && !sess.token.IsZero() && !sess.stale
}

// retryGate lets a stale session through to a re-login and turns every other
// state into the typed error the user acts on.
func (s *Service) retryGate(sess *session) error {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	if sess.stale && sess.failures < maxLoginFailures {
		return nil
	}
	return authRequired(sess.reason)
}

// rejected marks the token as refused and counts the failure. Three in a row stop
// the automatic logins until an explicit Connect.
func (s *Service) rejected(sess *session) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	sess.failures++
	sess.stale, sess.token = true, redact.Secret{}
	sess.notBefore = s.clk.Now().Add(backoff(sess.failures))
	if sess.failures >= maxLoginFailures {
		sess.state, sess.reason, sess.errCode = StateAuthRequired, ReasonTooManyFailures, errcode.ArgoCDAuthFailed
		return
	}
	sess.state, sess.reason, sess.errCode = StateError, ReasonNone, errcode.ArgoCDAuthFailed
}

// relogin runs the one automatic login after a 401. rejected is the token that
// was refused; if another request already replaced it there is nothing to do.
func (s *Service) relogin(ctx context.Context, p *Profile, b *body, sess *session, rejected redact.Secret) error {
	sess.loginMu.Lock()
	defer sess.loginMu.Unlock()
	if cur, ok := s.liveToken(sess); ok && cur != rejected {
		return nil
	}
	if p.AuthMode != AuthLocal {
		s.dropToken(p.ID, sess)
		s.setState(sess, StateAuthRequired, ReasonSessionExpired, errcode.ArgoCDAuthFailed)
		return authRequired(ReasonSessionExpired)
	}
	s.memMu.Lock()
	failures, wait := sess.failures, sess.notBefore.Sub(s.clk.Now())
	s.memMu.Unlock()
	if failures >= maxLoginFailures {
		return authRequired(ReasonTooManyFailures)
	}
	if wait > 0 {
		return errcode.New(errcode.ArgoCDAuthFailed, "the last login failed; retry after the backoff")
	}
	snap := s.vault.Snapshot()
	secret, ok, err := s.secretFor(ctx, p, b, false)
	if err != nil {
		return err
	}
	if !ok {
		// NEVER, or nothing stored: the host never asks by itself (ARGO-17).
		s.dropToken(p.ID, sess)
		s.setState(sess, StateAuthRequired, ReasonSecretNeeded, "")
		return authRequired(ReasonSecretNeeded)
	}
	s.setState(sess, StateRefreshing, ReasonNone, "")
	ctx, done := s.track(ctx, p.ID)
	defer done()
	token, err := s.authenticate(ctx, p, secret)
	if err != nil {
		s.resetKnown(p.ID, sess)
		if errcode.CodeOf(err) == errcode.ArgoCDAuthFailed {
			s.rejected(sess)
		} else {
			s.setState(sess, StateError, ReasonNone, errcode.CodeOf(err))
		}
		return err
	}
	return s.connected(p.ID, sess, token, snap)
}

func (s *Service) dropToken(id string, sess *session) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	sess.token, sess.exp = redact.Secret{}, time.Time{}
	s.red.Forget(id)
}

// resetKnown leaves the redactor knowing only the live token, or nothing: a
// password used for a login that failed must not stay in memory.
func (s *Service) resetKnown(id string, sess *session) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	if sess.token.IsZero() {
		s.red.Forget(id)
		return
	}
	s.red.Learn(id, sess.token)
}
