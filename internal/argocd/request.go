package argocd

import (
	"context"
	"net/http"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// Request calls one ArgoCD endpoint with the profile's token and returns the
// body. A 401 logs a local profile in again once and retries once; an api_token
// profile goes to auth_required (ARGO-17).
func (s *Service) Request(ctx context.Context, id, workspaceID string, ep Endpoint) ([]byte, error) {
	// The generation is read before the profile, so a Save that moves the
	// endpoint after the load ends this call's session.
	sess := s.sessionFor(id)
	gen := s.genOf(sess)
	p, b, err := s.load(ctx, id, workspaceID)
	if err != nil {
		return nil, err
	}
	token, ok := s.liveToken(sess, gen)
	if !ok {
		if err = s.retryGate(sess); err != nil {
			return nil, err
		}
		if err = s.relogin(ctx, &p, &b, sess, gen, redact.Secret{}); err != nil {
			return nil, err
		}
		if token, ok = s.liveToken(sess, gen); !ok {
			return nil, errSessionEnded()
		}
	}
	status, data, err := s.call(ctx, &p, ep, token)
	if err != nil {
		return nil, err
	}
	if status == http.StatusUnauthorized {
		status, data, err = s.retryAfterRejection(ctx, &p, &b, sess, gen, ep, token)
		if err != nil {
			return nil, err
		}
	}
	if status != http.StatusOK {
		return nil, statusError(status)
	}
	return data, nil
}

// retryAfterRejection logs in again once after a 401 and repeats the call once.
func (s *Service) retryAfterRejection(ctx context.Context, p *Profile, b *body, sess *session, gen uint64, ep Endpoint, rejected redact.Secret) (int, []byte, error) {
	if err := s.relogin(ctx, p, b, sess, gen, rejected); err != nil {
		return 0, nil, err
	}
	fresh, ok := s.liveToken(sess, gen)
	if !ok {
		return 0, nil, errSessionEnded()
	}
	status, data, err := s.call(ctx, p, ep, fresh)
	if err != nil {
		return 0, nil, err
	}
	if status == http.StatusUnauthorized {
		s.rejected(sess, gen)
		return 0, nil, errcode.New(errcode.ArgoCDAuthFailed, "the server rejected the new token")
	}
	return status, data, nil
}

func (s *Service) call(ctx context.Context, p *Profile, ep Endpoint, token redact.Secret) (int, []byte, error) {
	ctx, done := s.track(ctx, p.ID)
	defer done()
	return s.client(p).do(ctx, http.MethodGet, ep.path(), nil, token)
}

// liveToken returns the token only while the session is still the one of gen: a
// session ended since belongs to another connection of the profile.
func (s *Service) liveToken(sess *session, gen uint64) (redact.Secret, bool) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	return sess.token, sess.gen == gen && sess.state == StateConnected && !sess.token.IsZero() && !sess.stale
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
// the automatic logins until an explicit Connect after the delay.
func (s *Service) rejected(sess *session, gen uint64) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	if sess.gen != gen {
		return
	}
	sess.failures++
	sess.stale, sess.token = true, redact.Secret{}
	s.red.ForgetKind(sess.id, kindToken)
	sess.notBefore = s.clk.Now().Add(backoff(sess.failures))
	if sess.failures >= maxLoginFailures {
		sess.state, sess.reason, sess.errCode = StateAuthRequired, ReasonTooManyFailures, errcode.ArgoCDAuthFailed
		return
	}
	sess.state, sess.reason, sess.errCode = StateError, ReasonNone, errcode.ArgoCDAuthFailed
}

// relogin runs the one automatic login after a 401. rejected is the token that
// was refused; if another request already replaced it there is nothing to do.
func (s *Service) relogin(ctx context.Context, p *Profile, b *body, sess *session, gen uint64, rejected redact.Secret) error {
	sess.loginMu.Lock()
	defer sess.loginMu.Unlock()
	if cur, ok := s.liveToken(sess, gen); ok && cur != rejected {
		return nil
	}
	if p.AuthMode != AuthLocal {
		s.dropToken(sess, gen)
		s.setState(sess, gen, StateAuthRequired, ReasonSessionExpired, errcode.ArgoCDAuthFailed)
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
		s.dropToken(sess, gen)
		s.setState(sess, gen, StateAuthRequired, ReasonSecretNeeded, "")
		return authRequired(ReasonSecretNeeded)
	}
	if s.genOf(sess) != gen {
		return errSessionEnded()
	}
	s.setState(sess, gen, StateRefreshing, ReasonNone, "")
	ctx, done := s.track(ctx, p.ID)
	defer done()
	token, err := s.authenticate(ctx, p, secret)
	if err != nil {
		if errcode.CodeOf(err) == errcode.ArgoCDAuthFailed {
			s.rejected(sess, gen)
		} else {
			s.setState(sess, gen, StateError, ReasonNone, errcode.CodeOf(err))
		}
		return err
	}
	return s.connected(sess, token, snap, gen)
}

func (s *Service) dropToken(sess *session, gen uint64) {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	if sess.gen != gen {
		return
	}
	sess.token, sess.exp = redact.Secret{}, time.Time{}
	s.red.ForgetKind(sess.id, kindToken)
}
