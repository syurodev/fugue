package app

import (
	"encoding/json"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

type sshTopicHarness struct {
	svc *SSHConfigService
	db  *DatabaseService
	sub *Subscription
}

func newSSHTopicHarness(t *testing.T) *sshTopicHarness {
	t.Helper()
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	hp := startAppStateHost(t, cheapVaultDataDir(t), clk)
	closeAppStateHost(t, hp)
	unlockCheapVault(t, hp)
	svc, err := hp.rt.SSHConfigService()
	if err != nil {
		t.Fatal(err)
	}
	db, err := hp.rt.DatabaseService()
	if err != nil {
		t.Fatal(err)
	}
	sub, err := hp.rt.hub.Subscribe(t.Context(), SubscribeParams{Topic: TopicSSH, Principal: testAppPrincipal})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(sub.Close)
	return &sshTopicHarness{svc: svc, db: db, sub: sub}
}

// next returns the next event's type and payload.
func (h *sshTopicHarness) next(t *testing.T) (string, sshEventWire) {
	t.Helper()
	ev, ok := nextWithin(t, h.sub, "ssh event")
	if !ok {
		t.Fatal("the ssh topic ended")
	}
	var wire sshEventWire
	if err := json.Unmarshal(ev.Payload, &wire); err != nil {
		t.Fatal(err)
	}
	return ev.Type, wire
}

// Events are published synchronously before a write returns, so after a
// refused write the next event must be the one of a later marker write.
func (h *sshTopicHarness) assertNextIsMarker(t *testing.T, refused string) {
	t.Helper()
	marker, err := h.svc.Save(t.Context(), testAppPrincipal, &SSHSaveInput{Config: sshTestConfig("marker " + refused)})
	if err != nil {
		t.Fatal(err)
	}
	if typ, wire := h.next(t); typ != EventSSHSaved || wire.ConfigID != marker.ID {
		t.Fatalf("%s published %q %+v before the marker", refused, typ, wire)
	}
}

func TestSSHTopicIsSilentWhenAWriteDoesNothing(t *testing.T) {
	t.Parallel()
	h := newSSHTopicHarness(t)
	ctx := t.Context()
	cfg, err := h.svc.Save(ctx, testAppPrincipal, &SSHSaveInput{Config: sshTestConfig("bastion")})
	if err != nil {
		t.Fatal(err)
	}
	h.next(t) // the Save above
	conn := dbTestConnection("behind")
	conn.SSHConfigID = cfg.ID
	if _, err = h.db.Save(ctx, testAppPrincipal, &DBSaveInput{Config: conn}); err != nil {
		t.Fatal(err)
	}

	res, err := h.svc.Delete(ctx, testAppPrincipal, cfg.ID, "", false)
	if err != nil || res.Deleted {
		t.Fatalf("Delete without confirm = %+v, %v", res, err)
	}
	h.assertNextIsMarker(t, "an unconfirmed Delete")

	bad := sshTestConfig("bad")
	bad.Host = "-oProxyCommand=x"
	if _, err = h.svc.Save(ctx, testAppPrincipal, &SSHSaveInput{Config: bad}); errcode.CodeOf(err) != errcode.SSHInvalidConfig {
		t.Fatalf("invalid Save = %v", err)
	}
	h.assertNextIsMarker(t, "an invalid Save")
}

// A workspace-scoped configuration reports its workspace on every kind of event.
func TestSSHTopicCarriesTheWorkspaceOfAScopedConfiguration(t *testing.T) {
	t.Parallel()
	h := newSSHTopicHarness(t)
	ctx := t.Context()
	cfg := sshTestConfig("ws bastion")
	cfg.Scope = SSHScope{Kind: "workspace", WorkspaceID: testWorkspaceID}
	saved, err := h.svc.Save(ctx, testAppPrincipal, &SSHSaveInput{Config: cfg})
	if err != nil {
		t.Fatal(err)
	}
	h.assertNext(t, EventSSHSaved, saved.ID)
	dup, err := h.svc.Duplicate(ctx, testAppPrincipal, saved.ID, testWorkspaceID, "")
	if err != nil {
		t.Fatal(err)
	}
	h.assertNext(t, EventSSHDuplicated, dup.ID)
	if _, err = h.svc.TrustHostKey(ctx, testAppPrincipal, saved.ID, testWorkspaceID, "SHA256:"+"A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8S9t0U1v"); err != nil {
		t.Fatal(err)
	}
	h.assertNext(t, EventSSHHostTrusted, saved.ID)
	if _, err = h.svc.Delete(ctx, testAppPrincipal, saved.ID, testWorkspaceID, false); err != nil {
		t.Fatal(err)
	}
	h.assertNext(t, EventSSHDeleted, saved.ID)
}

func (h *sshTopicHarness) assertNext(t *testing.T, wantType, wantID string) {
	t.Helper()
	typ, wire := h.next(t)
	if typ != wantType || wire.ConfigID != wantID || wire.WorkspaceID != testWorkspaceID {
		t.Fatalf("event = %q %+v, want %q for %s in workspace %s", typ, wire, wantType, wantID, testWorkspaceID)
	}
}
