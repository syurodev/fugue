package hostapi

import (
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

const (
	modeBypass     = "bypassPermissions"
	modePlan       = "plan"
	modeFakeModel  = "fake-model"
	modeFakeEffort = "high"
	modeAnySession = "any-session"
)

// FUG-134 over the Host API: the capability lists the allowlist, a start and a
// switch carry the mode, and the typed rejections never echo the value.
func TestVendorPermissionModeOverTheHostAPI(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())

	probe, err := v.vendors.ProbeVendors(t.Context(), connect.NewRequest(&vendorsv1.ProbeVendorsRequest{}))
	if err != nil {
		t.Fatal(err)
	}
	capability := probe.Msg.Probes[0].GetCapability()
	if capability.GetPermissionModeSwitch() != vendorsv1.PermissionModeSwitch_PERMISSION_MODE_SWITCH_IMMEDIATE {
		t.Fatalf("capability switch = %v, want immediate", capability.GetPermissionModeSwitch())
	}
	for _, mode := range capability.GetPermissionModes() {
		if mode == modeBypass {
			t.Fatal("bypassPermissions must never be listed")
		}
	}
	if len(capability.GetPermissionModes()) == 0 {
		t.Fatal("the claude capability lists no permission modes")
	}

	started, err := v.vendors.StartSession(t.Context(), connect.NewRequest(&vendorsv1.StartSessionRequest{
		CommandId: "mode-start-1", Vendor: vendorsv1.Vendor_VENDOR_CLAUDE, WorkspaceId: wsID,
		Profile: &vendorsv1.SessionProfile{Model: modeFakeModel, Effort: modeFakeEffort, PermissionMode: modePlan},
	}))
	if err != nil {
		t.Fatal(err)
	}
	if got := started.Msg.Session.GetPermissionMode(); got != modePlan {
		t.Fatalf("started session mode = %q, want plan", got)
	}
	sessionID := started.Msg.Session.SessionId

	switched, err := v.vendors.SetSessionMode(t.Context(), connect.NewRequest(&vendorsv1.SetSessionModeRequest{CommandId: "mode-set-1", SessionId: sessionID, Mode: "acceptEdits"}))
	if err != nil {
		t.Fatal(err)
	}
	if got := switched.Msg.Session.GetPermissionMode(); got != "acceptEdits" {
		t.Fatalf("switched session mode = %q, want acceptEdits", got)
	}

	assertBadModesRefused(t, v, sessionID)
	_, err = v.vendors.StartSession(t.Context(), connect.NewRequest(&vendorsv1.StartSessionRequest{
		CommandId: "mode-start-bad", Vendor: vendorsv1.Vendor_VENDOR_CLAUDE, WorkspaceId: wsID,
		Profile: &vendorsv1.SessionProfile{PermissionMode: modeBypass},
	}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.VendorInvalidMode)
	_, err = v.vendors.SetSessionMode(t.Context(), connect.NewRequest(&vendorsv1.SetSessionModeRequest{CommandId: "mode-missing", SessionId: "no-such-session", Mode: modePlan}))
	assertConnectCode(t, err, connect.CodeNotFound, errcode.VendorSessionNotFound)
}

func TestVendorSetSessionModeIsDeniedToTheSessionPrincipal(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	v.srv.mu.Lock()
	for _, st := range v.srv.conns {
		st.mu.Lock()
		st.kind = app.ClientKind("session")
		st.mu.Unlock()
	}
	v.srv.mu.Unlock()
	_, err := v.vendors.SetSessionMode(t.Context(), connect.NewRequest(&vendorsv1.SetSessionModeRequest{CommandId: "denied-mode", SessionId: modeAnySession, Mode: modePlan}))
	assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
}

func assertBadModesRefused(t *testing.T, v *vendorHost, sessionID string) {
	t.Helper()
	for i, bad := range []string{modeBypass, "", "plan --x"} {
		_, err := v.vendors.SetSessionMode(t.Context(), connect.NewRequest(&vendorsv1.SetSessionModeRequest{CommandId: "mode-bad-" + string(rune('a'+i)), SessionId: sessionID, Mode: bad}))
		assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.VendorInvalidMode)
		if bad != "" && strings.Contains(err.Error(), bad) {
			t.Fatalf("error %q echoes the mode", err)
		}
	}
}
