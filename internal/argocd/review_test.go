package argocd

import (
	"context"
	"net/http"
	"net/url"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

// TestArgoSecretNeverFollowsAProfileToAnotherEndpoint: moving a profile to a new
// base_url, username or auth_mode drops its secret, so the old password cannot
// reach the new server.
func TestArgoSecretNeverFollowsAProfileToAnotherEndpoint(t *testing.T) {
	t.Parallel()
	moves := map[string]func(*Profile, string){
		"base_url": func(p *Profile, other string) { p.BaseURL = other },
		"username": func(p *Profile, _ string) { p.Username = "someone-else" },
		"mode":     func(p *Profile, _ string) { p.AuthMode = AuthAPIToken },
	}
	for _, mode := range []SaveMode{SaveForever, SaveUntilRestart} {
		for name, move := range moves {
			t.Run(string(mode)+" "+name, func(t *testing.T) {
				t.Parallel()
				assertSecretDroppedOnMove(t, mode, move)
			})
		}
	}
	t.Run("a new secret travels with the move", func(t *testing.T) {
		t.Parallel()
		f := newFixture(t)
		second := newFakeArgo(t)
		p := f.local("moving-with-secret")
		saved := f.save(&p, "old-password-value")
		saved.BaseURL = second.URL
		if _, err := f.svc.Save(t.Context(), &SaveInput{Profile: saved, Secret: redact.NewSecret(testPassword)}); err != nil {
			t.Fatal(err)
		}
		f.connect(saved.ID)
	})
}

func assertSecretDroppedOnMove(t *testing.T, mode SaveMode, move func(*Profile, string)) {
	t.Helper()
	f := newFixture(t)
	second := newFakeArgo(t)
	p := f.local("moving")
	p.SaveMode = mode
	saved := f.save(&p, testPassword)
	f.connect(saved.ID)
	move(&saved, second.URL)
	moved, err := f.svc.Save(t.Context(), &SaveInput{Profile: saved})
	if err != nil {
		t.Fatal(err)
	}
	if moved.HasSecret || f.secrets.count() != 0 || f.svc.hasMemory(saved.ID) {
		t.Fatalf("the secret survived the move: has_secret=%v stored=%d ram=%v", moved.HasSecret, f.secrets.count(), f.svc.hasMemory(saved.ID))
	}
	_, err = f.svc.Connect(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.ArgoCDAuthRequired)
	if second.logins.Load() != 0 {
		t.Fatal("the old password reached the second server")
	}
}

// withMode returns the stored profile with another save mode.
func (f *fixture) withMode(id string, mode SaveMode) Profile {
	f.t.Helper()
	p, err := f.svc.Get(f.t.Context(), id, "")
	if err != nil {
		f.t.Fatal(err)
	}
	p.SaveMode = mode
	return p
}

func (f *fixture) withModeP(id string, mode SaveMode) *Profile {
	p := f.withMode(id, mode)
	return &p
}

func (f *fixture) saveWith(p *Profile, secret string, clearSecret bool) error {
	_, err := f.svc.Save(f.t.Context(), &SaveInput{Profile: *p, Secret: redact.NewSecret(secret), ClearSecret: clearSecret})
	return err
}

func TestArgoModeChangeFromRAMToStoreDropsTheRAMCopy(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.untilRestart("ram-to-store")
	wantCode(t, f.saveWith(f.withModeP(p.ID, SaveForever), "", false), errcode.ArgoCDInvalidProfile)
	if !f.svc.hasMemory(p.ID) {
		t.Fatal("a refused save dropped the RAM copy")
	}
	if err := f.saveWith(f.withModeP(p.ID, SaveForever), testPassword, false); err != nil {
		t.Fatal(err)
	}
	if f.svc.hasMemory(p.ID) || f.secrets.count() != 1 {
		t.Fatalf("ram=%v stored=%d, want the secret in the store only", f.svc.hasMemory(p.ID), f.secrets.count())
	}
	// Back again: the old RAM copy must not come back.
	wantCode(t, f.saveWith(f.withModeP(p.ID, SaveUntilRestart), "", false), errcode.ArgoCDInvalidProfile)
	if err := f.saveWith(f.withModeP(p.ID, SaveUntilRestart), "", true); err != nil {
		t.Fatal(err)
	}
	if f.svc.hasMemory(p.ID) || f.secrets.count() != 0 {
		t.Fatal("a secret is left after clear_secret")
	}
}

func TestArgoModeChangeFromStoreToRAMKeepsTheStoredSecretUntilTold(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("store-to-ram")
	saved := f.save(&p, testPassword)
	wantCode(t, f.saveWith(f.withModeP(saved.ID, SaveUntilRestart), "", false), errcode.ArgoCDInvalidProfile)
	if f.secrets.count() != 1 {
		t.Fatal("a refused save deleted the stored secret")
	}
	if err := f.saveWith(f.withModeP(saved.ID, SaveUntilRestart), testPassword, false); err != nil {
		t.Fatal(err)
	}
	if f.secrets.count() != 0 || !f.svc.hasMemory(saved.ID) {
		t.Fatalf("stored=%d ram=%v, want RAM only", f.secrets.count(), f.svc.hasMemory(saved.ID))
	}
}

func TestArgoModeChangeToNeverNeedsClearSecret(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.untilRestart("to-never")
	wantCode(t, f.saveWith(f.withModeP(p.ID, SaveNever), "", false), errcode.ArgoCDInvalidProfile)
	if err := f.saveWith(f.withModeP(p.ID, SaveNever), "", true); err != nil {
		t.Fatal(err)
	}
	if f.svc.hasMemory(p.ID) {
		t.Fatal("the RAM copy survived")
	}
}

func TestArgoModeChangeWithNothingToDiscardIsFree(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("nothing")
	saved := f.save(&p, "")
	if err := f.saveWith(f.withModeP(saved.ID, SaveNever), "", false); err != nil {
		t.Fatal(err)
	}
}

// endLogin holds a login at the server, runs end while it is in flight and
// returns Connect's error.
func (f *fixture) endLoginWith(id string, end func()) error {
	f.t.Helper()
	gate := make(chan struct{})
	f.t.Cleanup(func() {
		select {
		case <-gate:
		default:
			close(gate)
		}
	})
	f.argo.mu.Lock()
	f.argo.loginGate, f.argo.loginSeen = gate, make(chan struct{}, 1)
	seen := f.argo.loginSeen
	f.argo.mu.Unlock()
	res := make(chan error, 1)
	task := supervise.Go(f.t.Context(), "argocd.test.connect", func(ctx context.Context) error {
		_, err := f.svc.Connect(ctx, id, "")
		res <- err
		return nil
	})
	<-seen
	end()
	err := <-res
	if waitErr := task.Wait(); waitErr != nil {
		f.t.Fatal(waitErr)
	}
	return err
}

func (f *fixture) assertNothingLeft(id string) {
	f.t.Helper()
	f.svc.memMu.Lock()
	defer f.svc.memMu.Unlock()
	if sess, ok := f.svc.sessions[id]; ok && (sess.state != StateDisconnected || !sess.token.IsZero()) {
		f.t.Fatalf("session = %q with token set %v, want disconnected and empty", sess.state, !sess.token.IsZero())
	}
	if n := f.svc.red.Known(); n != 0 {
		f.t.Fatalf("redactor knows %d values", n)
	}
}

// TestArgoSignOutDuringALoginLeavesNothing: a sign out while a login is in
// flight must not let the login bring the session back.
func TestArgoSignOutDuringALoginLeavesNothing(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("race-signout")
	saved := f.save(&p, testPassword)
	err := f.endLoginWith(saved.ID, func() {
		if signErr := f.svc.SignOut(t.Context(), saved.ID, ""); signErr != nil {
			t.Error(signErr)
		}
	})
	if err == nil {
		t.Fatal("the canceled login reported success")
	}
	f.assertNothingLeft(saved.ID)
	if st := f.status(saved.ID); st.State != StateDisconnected {
		t.Fatalf("status = %+v, want disconnected", st)
	}
}

func TestArgoDeleteDuringALoginLeavesNothing(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("race-delete")
	saved := f.save(&p, testPassword)
	if err := f.endLoginWith(saved.ID, func() {
		if delErr := f.svc.Delete(t.Context(), saved.ID, ""); delErr != nil {
			t.Error(delErr)
		}
	}); err == nil {
		t.Fatal("the canceled login reported success")
	}
	f.assertNothingLeft(saved.ID)
	f.svc.memMu.Lock()
	_, kept := f.svc.sessions[saved.ID]
	f.svc.memMu.Unlock()
	if kept {
		t.Fatal("Delete left the session entry behind")
	}
}

// TestArgoAnEndedSessionIgnoresALateResult: the generation check, without a race.
func TestArgoAnEndedSessionIgnoresALateResult(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("late")
	saved := f.save(&p, testPassword)
	sess := f.svc.sessionFor(saved.ID)
	gen := f.svc.genOf(sess)
	snap := f.vault.Snapshot()
	f.svc.dropSession(saved.ID)
	err := f.svc.connected(sess, redact.NewSecret("late-token-value"), snap, gen)
	wantCode(t, err, errcode.Canceled)
	f.svc.failLogin(sess, gen, errcode.New(errcode.ArgoCDAuthFailed, "late"))
	f.assertNothingLeft(saved.ID)
	if st := f.status(saved.ID); st.State != StateDisconnected {
		t.Fatalf("a late failure changed the state to %+v", st)
	}
}

// TestArgoEndpointCannotLeaveTheBaseURL: the token goes only to paths on the
// profile's own origin.
func TestArgoEndpointCannotLeaveTheBaseURL(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	evil, hits, _ := otherOrigin(t)
	host := evil.Listener.Addr().String()
	c := newClient(f.argo.URL, false, nil, NewRedactor(), f.svc.log, f.clk)
	for _, path := range []string{"@" + host + "/x", "//" + host + "/x", "x", "", Endpoint(99).path()} {
		_, _, err := c.do(t.Context(), http.MethodGet, path, nil, redact.NewSecret("tok-value-123"))
		wantCode(t, err, errcode.ArgoCDInvalidProfile)
	}
	if hits.Load() != 0 {
		t.Fatal("the other host was reached")
	}
	if EndpointApplications.path() == "" || EndpointUserinfo.path() == "" {
		t.Fatal("a named endpoint has no path")
	}
}

func TestArgoDefaultPortsAreOneOrigin(t *testing.T) {
	t.Parallel()
	for in, want := range map[string]string{
		"https://Argo.example.com:443":  testArgoOrigin,
		"http://127.0.0.1:80":           "http://127.0.0.1",
		"https://argo.example.com:8443": "https://argo.example.com:8443",
		"https://argo.example.com:80":   "https://argo.example.com:80",
		"http://[::1]:80/":              "http://[::1]",
	} {
		got, err := normalizeBaseURL(in)
		if err != nil || got != want {
			t.Errorf("normalizeBaseURL(%q) = %q, %v; want %q", in, got, err, want)
		}
	}
	c := &client{base: testArgoOrigin}
	prev := mustRequest(t, "https://argo.example.com/api/v1/applications")
	for _, next := range []string{"https://argo.example.com:443/login", "https://ARGO.example.com/login"} {
		if err := c.checkRedirect(mustRequest(t, next), []*http.Request{prev}); err != nil {
			t.Errorf("redirect to %q refused: %v", next, err)
		}
	}
	for _, next := range []string{"https://argo.example.com:8443/x", "http://argo.example.com/x", "https://other.example.com/x"} {
		wantCode(t, c.checkRedirect(mustRequest(t, next), []*http.Request{prev}), errcode.ArgoCDRedirectBlocked)
	}
}

func mustRequest(t *testing.T, raw string) *http.Request {
	t.Helper()
	u, err := url.Parse(raw)
	if err != nil {
		t.Fatal(err)
	}
	return &http.Request{URL: u, Header: http.Header{}}
}

// TestArgoStatusClasses: a refusal, a rate limit and a server fault are told apart.
func TestArgoStatusClasses(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("classes")
	saved := f.save(&p, testPassword)
	f.connect(saved.ID)
	for status, want := range map[int]errcode.Code{
		http.StatusForbidden:           errcode.ArgoCDClientError,
		http.StatusNotFound:            errcode.ArgoCDClientError,
		http.StatusTooManyRequests:     errcode.ArgoCDRateLimited,
		http.StatusBadGateway:          errcode.ArgoCDServerError,
		http.StatusInternalServerError: errcode.ArgoCDServerError,
		http.StatusNoContent:           errcode.ArgoCDRequestFailed,
	} {
		f.argo.mu.Lock()
		f.argo.appsStatus = status
		f.argo.mu.Unlock()
		_, err := f.svc.Request(t.Context(), saved.ID, "", EndpointApplications)
		wantCode(t, err, want)
	}
}

// TestArgoExplicitConnectCountsFailuresAndWaits: a wrong password cannot be tried
// in a tight loop, and waiting out the delay always allows another try.
func TestArgoExplicitConnectCountsFailuresAndWaits(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("hammer")
	saved := f.save(&p, "wrong-password-value")
	for i := 1; i <= maxLoginFailures; i++ {
		_, err := f.svc.Connect(t.Context(), saved.ID, "")
		wantCode(t, err, errcode.ArgoCDAuthFailed)
		before := f.argo.logins.Load()
		_, err = f.svc.Connect(t.Context(), saved.ID, "")
		wantCode(t, err, errcode.ArgoCDAuthFailed)
		if f.argo.logins.Load() != before {
			t.Fatalf("attempt %d: a second Connect inside the delay reached the server", i)
		}
		f.clk.Advance(backoff(i) + 1)
	}
	if st := f.status(saved.ID); st.Reason != ReasonTooManyFailures {
		t.Fatalf("status = %+v, want too_many_failures", st)
	}
	good := f.local("hammer")
	good.ID = saved.ID
	if _, err := f.svc.Save(t.Context(), &SaveInput{Profile: good, Secret: redact.NewSecret(testPassword)}); err != nil {
		t.Fatal(err)
	}
	f.clk.Advance(maxBackoff)
	if st := f.connect(saved.ID); st.State != StateConnected {
		t.Fatalf("status = %+v, want connected after waiting out the delay", st)
	}
}

// TestArgoRedactorKeepsThePasswordAndTheLiveTokenMasked: neither value is
// unmasked by a login, a relogin or a failed login.
func TestArgoRedactorKeepsThePasswordAndTheLiveTokenMasked(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.untilRestart("masked")
	token, _ := f.svc.liveToken(f.svc.sessionFor(p.ID), f.svc.genOf(f.svc.sessionFor(p.ID)))
	masked := func() {
		t.Helper()
		for _, v := range []string{testPassword, token.Reveal()} {
			if f.svc.Redactor().Redact(v) == v {
				t.Fatalf("a held value is not masked (known=%d)", f.svc.Redactor().Known())
			}
		}
	}
	masked()
	f.argo.revokeAll()
	if _, err := f.svc.Request(t.Context(), p.ID, "", EndpointApplications); err != nil {
		t.Fatal(err)
	}
	// The password stays masked after the relogin; the old token was replaced.
	if f.svc.Redactor().Redact(testPassword) == testPassword || f.svc.Redactor().Known() != 2 {
		t.Fatalf("after relogin known=%d", f.svc.Redactor().Known())
	}
}
