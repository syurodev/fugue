package argocd

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// otherOrigin is a server a redirect points at; it records what reaches it.
func otherOrigin(t *testing.T) (*httptest.Server, *atomic.Int32, *atomic.Value) {
	t.Helper()
	var hits atomic.Int32
	var auth atomic.Value
	auth.Store("")
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		hits.Add(1)
		auth.Store(r.Header.Get("Authorization"))
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(srv.Close)
	return srv, &hits, &auth
}

// TestArgoE09RedirectToAnotherOriginIsNotFollowedAndLeaksNothing.
func TestArgoE09RedirectToAnotherOriginIsNotFollowedAndLeaksNothing(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	other, hits, auth := otherOrigin(t)
	p := f.local("redirect")
	saved := f.save(&p, testPassword)
	f.connect(saved.ID)
	f.argo.mu.Lock()
	f.argo.redirectTo = other.URL + "/steal"
	f.argo.mu.Unlock()
	_, err := f.svc.Request(t.Context(), saved.ID, "", EndpointApplications)
	wantCode(t, err, errcode.ArgoCDRedirectBlocked)
	if hits.Load() != 0 || auth.Load() != "" {
		t.Fatalf("the other origin was reached (hits=%d, Authorization=%q)", hits.Load(), auth.Load())
	}
	// A second hostname for the same machine is another origin too.
	f.argo.mu.Lock()
	f.argo.redirectTo = strings.Replace(f.argo.URL, "127.0.0.1", "localhost", 1) + "/x"
	f.argo.mu.Unlock()
	_, err = f.svc.Request(t.Context(), saved.ID, "", EndpointApplications)
	wantCode(t, err, errcode.ArgoCDRedirectBlocked)
}

func TestArgoE09RedirectInsideTheOriginIsFollowed(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("same-origin")
	saved := f.save(&p, testPassword)
	f.connect(saved.ID)
	// The path /api/version answers without a token, so following works and
	// the answer is not the application list.
	f.argo.mu.Lock()
	f.argo.redirectTo = "/api/version"
	f.argo.mu.Unlock()
	if _, err := f.svc.Request(t.Context(), saved.ID, "", EndpointApplications); err != nil {
		t.Fatalf("a redirect inside the origin failed: %v", err)
	}
}

// TestArgoE09HTTPSToHTTPIsRefused: an https profile never follows to http.
func TestArgoE09HTTPSToHTTPIsRefused(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	plain, hits, _ := otherOrigin(t)
	tlsSrv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Location", plain.URL)
		w.WriteHeader(http.StatusFound)
	}))
	t.Cleanup(tlsSrv.Close)
	c := newClient(tlsSrv.URL, true, nil, NewRedactor(), f.svc.log, f.clk)
	_, _, err := c.do(t.Context(), http.MethodGet, "/api/v1/settings", nil, redactSecret("tok"))
	wantCode(t, err, errcode.ArgoCDRedirectBlocked)
	if hits.Load() != 0 {
		t.Fatal("the http origin was reached")
	}
}

func TestArgoE09TooManyRedirects(t *testing.T) {
	t.Parallel()
	loop := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Location", r.URL.Path+"x")
		w.WriteHeader(http.StatusFound)
	}))
	t.Cleanup(loop.Close)
	f := newFixture(t)
	c := newClient(loop.URL, false, nil, NewRedactor(), f.svc.log, f.clk)
	_, _, err := c.do(t.Context(), http.MethodGet, "/a", nil, redactSecret(""))
	wantCode(t, err, errcode.ArgoCDRedirectBlocked)
}
