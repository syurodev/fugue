package argocd

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// TestArgoE01ProbeTellsSSOFromLocalOnly: ProbeServer reads the two public
// endpoints and tells a server with OIDC or Dex from a local-only one.
func TestArgoE01ProbeTellsSSOFromLocalOnly(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct {
		settings string
		want     ProbeResult
	}{
		"oidc":           {`{"oidcConfig":{"name":"Keycloak","clientID":"argocd"},"userLoginsDisabled":false}`, ProbeResult{Version: "v3.0.11+abc", SSO: true, Local: true}},
		"oidc only":      {`{"oidcConfig":{"name":"Keycloak"},"userLoginsDisabled":true}`, ProbeResult{Version: "v3.0.11+abc", SSO: true, Local: false}},
		"dex":            {`{"dexConfig":{"connectors":[{"name":"GitHub"}]}}`, ProbeResult{Version: "v3.0.11+abc", SSO: true, Local: true}},
		"local only":     {`{"appLabelKey":"app","userLoginsDisabled":false}`, ProbeResult{Version: "v3.0.11+abc", SSO: false, Local: true}},
		"null oidc":      {`{"oidcConfig":null}`, ProbeResult{Version: "v3.0.11+abc", SSO: false, Local: true}},
		"empty settings": {`{}`, ProbeResult{Version: "v3.0.11+abc", SSO: false, Local: true}},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			f := newFixture(t)
			f.argo.settings = tc.settings
			got, err := f.svc.ProbeServer(t.Context(), f.argo.URL, false)
			if err != nil {
				t.Fatal(err)
			}
			if got != tc.want {
				t.Fatalf("probe = %+v, want %+v", got, tc.want)
			}
		})
	}
}

func TestArgoE01ProbeRefusesBadAnswersAndAddresses(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	_, err := f.svc.ProbeServer(t.Context(), "http://argocd.example.com", false)
	wantCode(t, err, errcode.ArgoCDInvalidProfile)
	bad := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { http.Error(w, "boom: secret-detail", http.StatusBadGateway) }))
	t.Cleanup(bad.Close)
	_, err = f.svc.ProbeServer(t.Context(), bad.URL, false)
	wantCode(t, err, errcode.ArgoCDRequestFailed)
	if strings.Contains(err.Error(), "secret-detail") {
		t.Fatalf("the server's text reached the error: %v", err)
	}
	tls := httptest.NewTLSServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) {}))
	t.Cleanup(tls.Close)
	_, err = f.svc.ProbeServer(t.Context(), tls.URL, false)
	wantCode(t, err, errcode.ArgoCDTLSFailed)
	if _, err = f.svc.ProbeServer(t.Context(), tls.URL, true); errcode.CodeOf(err) == errcode.ArgoCDTLSFailed {
		t.Fatalf("tls_insecure still failed the handshake: %v", err)
	}
}

func TestArgoE02LocalLoginThenApplications(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("login")
	saved := f.save(&p, testPassword)
	st := f.connect(saved.ID)
	if st.State != StateConnected || st.ExpiresAt.IsZero() {
		t.Fatalf("status = %+v, want connected with an expiry", st)
	}
	if _, err := f.svc.Request(t.Context(), saved.ID, "", EndpointApplications); err != nil {
		t.Fatal(err)
	}
	if f.argo.logins.Load() != 1 || f.argo.apps.Load() != 1 {
		t.Fatalf("logins=%d apps=%d, want 1 and 1", f.argo.logins.Load(), f.argo.apps.Load())
	}
}

func TestArgoE02WrongPasswordNeedsALogin(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("wrong")
	saved := f.save(&p, "not-the-password")
	_, err := f.svc.Connect(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.ArgoCDAuthFailed)
	st, _ := f.svc.GetAuthStatus(t.Context(), saved.ID, "")
	if st.State != StateAuthRequired || st.Reason != ReasonLoginNeeded {
		t.Fatalf("status = %+v", st)
	}
}

// TestArgoE02RelogsInOncePer401: a rejected token costs exactly one login and one
// retry.
func TestArgoE02RelogsInOncePer401(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("relogin")
	saved := f.save(&p, testPassword)
	f.connect(saved.ID)
	f.argo.revokeAll()
	if _, err := f.svc.Request(t.Context(), saved.ID, "", EndpointApplications); err != nil {
		t.Fatal(err)
	}
	if f.argo.logins.Load() != 2 || f.argo.apps.Load() != 2 {
		t.Fatalf("logins=%d apps=%d, want 2 and 2 (one 401, one retry)", f.argo.logins.Load(), f.argo.apps.Load())
	}
	if st, _ := f.svc.GetAuthStatus(t.Context(), saved.ID, ""); st.State != StateConnected {
		t.Fatalf("state = %q, want connected", st.State)
	}
}

// TestArgoE02StopsAfterThreeFailedLogins: when logins fail the host retries with
// backoff, and after the third failure in a row it stops and calls nothing.
func TestArgoE02StopsAfterThreeFailedLogins(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("lockout")
	saved := f.save(&p, testPassword)
	f.connect(saved.ID)
	f.argo.revokeAll()
	f.argo.setPassword("changed-on-the-server")
	for i := 1; i <= maxLoginFailures; i++ {
		_, err := f.svc.Request(t.Context(), saved.ID, "", EndpointApplications)
		wantCode(t, err, errcode.ArgoCDAuthFailed)
		if i < maxLoginFailures {
			// Inside the backoff nothing is sent.
			before := f.argo.logins.Load()
			_, err = f.svc.Request(t.Context(), saved.ID, "", EndpointApplications)
			wantCode(t, err, errcode.ArgoCDAuthFailed)
			if f.argo.logins.Load() != before {
				t.Fatal("a login was sent inside the backoff")
			}
			f.clk.Advance(backoff(i) + time.Second)
		}
	}
	st, _ := f.svc.GetAuthStatus(t.Context(), saved.ID, "")
	if st.State != StateAuthRequired || st.Reason != ReasonTooManyFailures {
		t.Fatalf("status = %+v, want auth_required too_many_failures", st)
	}
	logins, apps := f.argo.logins.Load(), f.argo.apps.Load()
	f.clk.Advance(time.Hour)
	_, err := f.svc.Request(t.Context(), saved.ID, "", EndpointApplications)
	wantCode(t, err, errcode.ArgoCDAuthRequired)
	if f.argo.logins.Load() != logins || f.argo.apps.Load() != apps {
		t.Fatal("the host called the server after it stopped")
	}
	// Only an explicit Connect starts again.
	f.argo.setPassword(testPassword)
	f.connect(saved.ID)
}

// TestArgoE02NeverModeAsksTheUserNotThePrompt: with save_mode NEVER a 401 goes to
// auth_required secret_needed and nothing is sent by the host.
func TestArgoE02NeverModeAsksTheUserNotThePrompt(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("never")
	p.SaveMode = SaveNever
	saved := f.save(&p, "")
	_, err := f.svc.Connect(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.ArgoCDAuthRequired)
	if st, _ := f.svc.GetAuthStatus(t.Context(), saved.ID, ""); st.Reason != ReasonSecretNeeded {
		t.Fatalf("status = %+v, want secret_needed", st)
	}
	if err := f.svc.ProvideSecret(t.Context(), saved.ID, "", redact.NewSecret(testPassword)); err != nil {
		t.Fatal(err)
	}
	f.connect(saved.ID)
	f.argo.revokeAll()
	logins := f.argo.logins.Load()
	_, err = f.svc.Request(t.Context(), saved.ID, "", EndpointApplications)
	wantCode(t, err, errcode.ArgoCDAuthRequired)
	st, _ := f.svc.GetAuthStatus(t.Context(), saved.ID, "")
	if st.State != StateAuthRequired || st.Reason != ReasonSecretNeeded || f.argo.logins.Load() != logins {
		t.Fatalf("status = %+v, logins %d -> %d; want secret_needed and no login", st, logins, f.argo.logins.Load())
	}
	// The provided secret was used once and is gone.
	_, err = f.svc.Connect(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.ArgoCDAuthRequired)
}

func TestArgoE02APITokenConnectsAndExpires(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.argo.mu.Lock()
	f.argo.valid["tok-live"] = true
	f.argo.mu.Unlock()
	p := f.local("token")
	p.AuthMode, p.Username = AuthAPIToken, ""
	saved := f.save(&p, "tok-live")
	f.connect(saved.ID)
	if _, err := f.svc.Request(t.Context(), saved.ID, "", EndpointApplications); err != nil {
		t.Fatal(err)
	}
	if got := f.argo.lastAuth.Load(); got != "Bearer tok-live" {
		t.Fatalf("Authorization = %v", got)
	}
	f.argo.revokeAll()
	_, err := f.svc.Request(t.Context(), saved.ID, "", EndpointApplications)
	wantCode(t, err, errcode.ArgoCDAuthRequired)
	if st, _ := f.svc.GetAuthStatus(t.Context(), saved.ID, ""); st.Reason != ReasonSessionExpired {
		t.Fatalf("status = %+v, want session_expired", st)
	}
	if f.argo.logins.Load() != 0 {
		t.Fatal("an api_token profile must never POST a login")
	}
	bad := f.local("badtoken")
	bad.AuthMode, bad.Username = AuthAPIToken, ""
	savedBad := f.save(&bad, "tok-wrong")
	_, err = f.svc.Connect(t.Context(), savedBad.ID, "")
	wantCode(t, err, errcode.ArgoCDAuthFailed)
}

// TestArgoTwoProfilesOnOneBaseURLKeepSeparateSessions: sessions are keyed by
// profile, not by server.
func TestArgoTwoProfilesOnOneBaseURLKeepSeparateSessions(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	a, b := f.local("alice"), f.local("bob")
	a.Username, b.Username = "alice", "bob"
	sa, sb := f.save(&a, testPassword), f.save(&b, testPassword)
	f.connect(sa.ID)
	f.connect(sb.ID)
	f.svc.SignOutNow(t, sa.ID)
	if st, _ := f.svc.GetAuthStatus(t.Context(), sa.ID, ""); st.State != StateDisconnected {
		t.Fatalf("alice = %+v, want disconnected", st)
	}
	if st, _ := f.svc.GetAuthStatus(t.Context(), sb.ID, ""); st.State != StateConnected {
		t.Fatalf("bob = %+v, want connected", st)
	}
	if _, err := f.svc.Request(t.Context(), sb.ID, "", EndpointApplications); err != nil {
		t.Fatal(err)
	}
	_, err := f.svc.Request(t.Context(), sa.ID, "", EndpointApplications)
	wantCode(t, err, errcode.ArgoCDAuthRequired)
	if f.argo.logins.Load() != 2 {
		t.Fatalf("logins = %d, want one per profile", f.argo.logins.Load())
	}
}

func (s *Service) SignOutNow(t *testing.T, id string) {
	t.Helper()
	if err := s.SignOut(t.Context(), id, ""); err != nil {
		t.Fatal(err)
	}
}
