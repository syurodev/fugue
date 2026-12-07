package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

const testWorkerLabelUUID = "3f2a9c1e-7b64-4d08-9e15-a0c2b7d4e6f1"

func workerLabelRequest(workerID string) *vendor.ServerRequest {
	return &vendor.ServerRequest{
		RequestID: "perm-1",
		ItemID:    testWorkerLabelUUID + ":call-1",
		WorkerID:  workerID,
		Method:    "session/request_permission",
		Kind:      vendor.ServerRequestConfirm,
		Summary:   "run ls",
		Options:   []string{approveOptionAllow},
		OptionDetails: []vendor.ServerRequestOption{
			{ID: approveOptionAllow, Name: agyLabelAllow, Kind: "allow_once"},
		},
	}
}

func TestRelayedWorkerIDReachesThePendingView(t *testing.T) {
	t.Parallel()
	for _, workerID := range []string{testWorkerLabelUUID, ""} {
		spec, err := buildCodexRelaySpec("sess", "turn", "op", workerLabelRequest(workerID))
		if err != nil {
			t.Fatal(err)
		}
		if spec.Binding.VendorRequestID != "perm-1" {
			t.Fatalf("vendor request id = %q, want the request id unchanged", spec.Binding.VendorRequestID)
		}
		view := viewFromTicket(&interaction.Ticket{Binding: spec.Binding, Summary: spec.Summary, Options: spec.Options})
		if view.WorkerID != workerID {
			t.Fatalf("view worker id = %q, want %q", view.WorkerID, workerID)
		}
	}
}

func TestToolCallWorkerIDIsPersistedInItemMetadata(t *testing.T) {
	t.Parallel()
	got := storeMetadata(transcript.ToolCallMetadata{ToolName: "run_command", Status: "failed", WorkerID: testWorkerLabelUUID})
	if got.WorkerID != testWorkerLabelUUID || got.Tool != "run_command" {
		t.Fatalf("stored metadata = %+v, want worker id and tool", got)
	}
}
