package argocd

import (
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// untilRestart returns a connected UNTIL_RESTART profile whose token and
// password the host holds in RAM.
func (f *fixture) untilRestart(name string) Profile {
	f.t.Helper()
	p := f.local(name)
	p.SaveMode = SaveUntilRestart
	saved := f.save(&p, testPassword)
	f.connect(saved.ID)
	if f.svc.Redactor().Known() == 0 {
		f.t.Fatal("the redactor learned nothing on connect")
	}
	return saved
}

func (f *fixture) assertCleared(id string) {
	f.t.Helper()
	if n := f.svc.Redactor().Known(); n != 0 {
		f.t.Fatalf("redactor knows %d values, want 0", n)
	}
	f.svc.memMu.Lock()
	defer f.svc.memMu.Unlock()
	if len(f.svc.memory) != 0 || len(f.svc.provided) != 0 {
		f.t.Fatalf("RAM secrets left: memory=%d provided=%d", len(f.svc.memory), len(f.svc.provided))
	}
	if sess, ok := f.svc.sessions[id]; ok && (!sess.token.IsZero() || sess.state != StateDisconnected) {
		f.t.Fatalf("session left: state=%q token set=%v", sess.state, !sess.token.IsZero())
	}
}

// TestArgoE05SignOutClearsTokenSecretAndRedactor.
func TestArgoE05SignOutClearsTokenSecretAndRedactor(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.untilRestart("signout")
	if err := f.svc.SignOut(t.Context(), p.ID, ""); err != nil {
		t.Fatal(err)
	}
	f.assertCleared(p.ID)
	_, err := f.svc.Request(t.Context(), p.ID, "", EndpointApplications)
	wantCode(t, err, errcode.ArgoCDAuthRequired)
}

func TestArgoE05DeleteClearsEverythingIncludingTheStoredSecret(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	forever := f.local("forever")
	saved := f.save(&forever, testPassword)
	f.connect(saved.ID)
	if f.secrets.count() != 1 {
		t.Fatalf("stored = %d", f.secrets.count())
	}
	if err := f.svc.Delete(t.Context(), saved.ID, ""); err != nil {
		t.Fatal(err)
	}
	f.assertCleared(saved.ID)
	if f.secrets.count() != 0 {
		t.Fatal("the stored secret survived the delete")
	}
	if _, err := f.svc.Get(t.Context(), saved.ID, ""); errcode.CodeOf(err) != errcode.ArgoCDNotFound {
		t.Fatalf("Get after delete: %v", err)
	}
}

func TestArgoE05VaultLockClearsTokensSecretsAndRedactor(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.untilRestart("lock")
	never := f.local("never")
	never.SaveMode = SaveNever
	sn := f.save(&never, "")
	if err := f.svc.ProvideSecret(t.Context(), sn.ID, "", redact.NewSecret("provided-for-next-connect")); err != nil {
		t.Fatal(err)
	}
	f.vault.Lock()
	f.assertCleared(p.ID)
	st, err := f.svc.GetAuthStatus(t.Context(), p.ID, "")
	if err != nil || st.State != StateDisconnected {
		t.Fatalf("status = %+v, %v; want disconnected", st, err)
	}
	_, err = f.svc.Request(t.Context(), p.ID, "", EndpointApplications)
	wantCode(t, err, errcode.FailedPrecondition)
}

// TestArgoE05LockCancelsRequestsInFlight.
func TestArgoE05LockCancelsRequestsInFlight(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	p := f.untilRestart("inflight")
	ctx, done := f.svc.track(t.Context(), p.ID)
	defer done()
	f.vault.Lock()
	select {
	case <-ctx.Done():
	default:
		t.Fatal("a vault lock left a tracked call running")
	}
}
