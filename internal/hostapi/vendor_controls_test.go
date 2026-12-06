package hostapi

import (
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/platform/errcode"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

func TestVendorControlsUnsupportedOnCodexAndAGY(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)

	probe, err := v.vendors.ProbeVendors(t.Context(), connect.NewRequest(&vendorsv1.ProbeVendorsRequest{
		Vendors: []vendorsv1.Vendor{vendorsv1.Vendor_VENDOR_CLAUDE},
	}))
	if err != nil {
		t.Fatal(err)
	}
	cap := probe.Msg.Probes[0].GetCapability()
	if !cap.GetLiveModelSwitch() || !cap.GetContextUsage() || !cap.GetLiveMcpControl() || !cap.GetBackgroundTaskControl() {
		t.Fatalf("claude capability missing live control flags: %+v", cap)
	}

	wsID := v.workspaceWithRoot(t, t.TempDir())
	codexStart, err := v.vendors.StartSession(t.Context(), connect.NewRequest(&vendorsv1.StartSessionRequest{
		CommandId: "ctrl-codex-start", Vendor: vendorsv1.Vendor_VENDOR_CODEX, WorkspaceId: wsID,
	}))
	if err != nil {
		t.Fatal(err)
	}
	codexID := codexStart.Msg.Session.SessionId

	_, err = v.vendors.SetSessionModel(t.Context(), connect.NewRequest(&vendorsv1.SetSessionModelRequest{
		CommandId: "ctrl-codex-model", SessionId: codexID, Model: "gpt-5",
	}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.VendorUnsupported)

	_, err = v.vendors.GetContextUsage(t.Context(), connect.NewRequest(&vendorsv1.GetContextUsageRequest{SessionId: codexID}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.VendorUnsupported)

	_, err = v.vendors.GetSessionMcpStatus(t.Context(), connect.NewRequest(&vendorsv1.GetSessionMcpStatusRequest{SessionId: codexID}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.VendorUnsupported)

	_, err = v.vendors.StopSessionTask(t.Context(), connect.NewRequest(&vendorsv1.StopSessionTaskRequest{
		CommandId: "ctrl-codex-stop", SessionId: codexID, TaskId: "t1",
	}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.VendorUnsupported)
}
