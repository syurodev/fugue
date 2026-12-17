package argocd

import (
	"context"
	"slices"
	"sync/atomic"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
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

func (f *fakeArgo) sawPassword(pw string) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return slices.Contains(f.passwords, pw)
}

const newPassword = "brand-new-password"

// movedWithNewSecret is the profile of saved moved to other with a new password.
func movedWithNewSecret(f *fixture, saved *Profile, other *fakeArgo) {
	other.setPassword(newPassword)
	moved := *saved
	moved.BaseURL = other.URL
	f.save(&moved, newPassword)
}

// TestArgoE03ConnectNeverSendsTheNewSecretToTheOldServer: a Save that moves the
// endpoint starts while Connect holds the login lock. Save ends the session and
// waits; Connect sees the new generation before it authenticates, so no login
// reaches the old server, and the new password never does either.
func TestArgoE03ConnectNeverSendsTheNewSecretToTheOldServer(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	other := newFakeArgo(t)
	p := f.local("race2")
	saved := f.save(&p, testPassword)
	var save *supervise.Task
	f.svc.beforeSecret = func() {
		f.svc.beforeSecret = nil
		other.setPassword(newPassword)
		moved := saved
		moved.BaseURL = other.URL
		save = supervise.Go(t.Context(), "moving-save", func(ctx context.Context) error {
			_, err := f.svc.Save(ctx, &SaveInput{Profile: moved, Secret: redactSecret(newPassword)})
			return err
		})
		sess := f.svc.sessionFor(saved.ID)
		testutil.Poll(t, "the moving save to end the session", func() bool { return f.svc.genOf(sess) != 0 })
	}
	_, err := f.svc.Connect(t.Context(), saved.ID, "")
	wantCode(t, err, errcode.Canceled)
	if saveErr := save.Wait(); saveErr != nil {
		t.Fatal(saveErr)
	}
	if f.argo.sawPassword(newPassword) || f.argo.logins.Load() != 0 {
		t.Fatalf("old server saw %d logins, new password seen: %v", f.argo.logins.Load(), f.argo.sawPassword(newPassword))
	}
}

// graceForBlockedLogin is how long a test waits for a login that should be held
// back by a lock; the wait ends at once if the login is not held back.
const graceForBlockedLogin = 300 * time.Millisecond

// TestArgoE03SaveWaitsForALoginThatStartedOnTheOldProfile: a Connect that begins
// after the new secret is written, but before the commit, must not reach the old
// server with it.
func TestArgoE03SaveWaitsForALoginThatStartedOnTheOldProfile(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	other := newFakeArgo(t)
	p := f.local("race3")
	saved := f.save(&p, testPassword)
	var reached atomic.Bool
	var connect *supervise.Task
	f.secrets.afterPut = func() {
		f.secrets.afterPut = nil
		f.svc.beforeSecret = func() { reached.Store(true) }
		connect = supervise.Go(t.Context(), "old-profile-connect", func(ctx context.Context) error {
			_, err := f.svc.Connect(ctx, saved.ID, "")
			return err
		})
		// A Connect that is not held back by the lock reaches the secret read at
		// once; a held one makes this wait run out, which is the passing case.
		ctx, cancel := context.WithTimeout(t.Context(), graceForBlockedLogin)
		defer cancel()
		if testutil.WaitFor(ctx, "the login to reach its secret read", reached.Load) == nil {
			t.Log("the login was not held back by the lock")
		}
	}
	movedWithNewSecret(f, &saved, other)
	if err := connect.Wait(); err == nil {
		t.Fatal("Connect succeeded against a profile that was being moved")
	}
	if f.argo.sawPassword(newPassword) {
		t.Fatal("old server saw the new password")
	}
}
