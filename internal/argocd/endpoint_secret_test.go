package argocd

import (
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// TestArgoE03ProvidedSecretDoesNotFollowAnEndpointMove: a secret provided for
// one server is dropped when the profile is saved against another, and the new
// server never sees it.
func TestArgoE03ProvidedSecretDoesNotFollowAnEndpointMove(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	other := newFakeArgo(t)
	p := f.local("moving")
	p.SaveMode = SaveNever
	saved := f.save(&p, "")
	if err := f.svc.ProvideSecret(t.Context(), saved.ID, "", redactSecret(testPassword)); err != nil {
		t.Fatal(err)
	}
	moved := saved
	moved.BaseURL = other.URL
	f.save(&moved, "")
	if f.svc.hasProvided(saved.ID) {
		t.Fatal("provided secret survived an endpoint change")
	}
	_, err := f.svc.Connect(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.ArgoCDAuthRequired)
	if st := f.status(saved.ID); st.Reason != ReasonSecretNeeded {
		t.Fatalf("status = %+v, want secret_needed", st)
	}
	if n := other.logins.Load(); n != 0 {
		t.Fatalf("new server got %d logins, want 0", n)
	}
	if n := f.argo.logins.Load(); n != 0 {
		t.Fatalf("old server got %d logins, want 0", n)
	}
}

// TestArgoE03ProvidedSecretDroppedWhenSaveModeChanges: moving NEVER to FOREVER
// with a new secret leaves no provided secret behind.
func TestArgoE03ProvidedSecretDroppedWhenSaveModeChanges(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.local("mode")
	p.SaveMode = SaveNever
	saved := f.save(&p, "")
	if err := f.svc.ProvideSecret(t.Context(), saved.ID, "", redactSecret("provided-old")); err != nil {
		t.Fatal(err)
	}
	if !f.svc.hasProvided(saved.ID) || f.svc.red.Known() == 0 {
		t.Fatal("provided secret not held")
	}
	saved.SaveMode = SaveForever
	f.save(&saved, testPassword)
	if f.svc.hasProvided(saved.ID) {
		t.Fatal("provided secret survived a save_mode change")
	}
}

// TestArgoE03ConnectIgnoresAProfileLoadedBeforeASaveMovedIt: a Save that commits
// between Connect's load and its attempt ends the attempt; no token of the old
// server is kept.
func TestArgoE03ConnectIgnoresAProfileLoadedBeforeASaveMovedIt(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	other := newFakeArgo(t)
	p := f.local("race")
	saved := f.save(&p, testPassword)
	f.svc.afterLoad = func() {
		f.svc.afterLoad = nil
		moved := saved
		moved.BaseURL = other.URL
		f.save(&moved, testPassword)
	}
	_, err := f.svc.Connect(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.Canceled)
	if st := f.status(saved.ID); st.State == StateConnected {
		t.Fatalf("status = %+v, want not connected", st)
	}
	if n := f.argo.logins.Load() + other.logins.Load(); n != 0 {
		t.Fatalf("logins = %d, want 0", n)
	}
}

func (s *Service) hasProvided(id string) bool {
	s.memMu.Lock()
	defer s.memMu.Unlock()
	_, ok := s.provided[id]
	return ok
}
