package agy

import (
	"fmt"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	testWorkerUUID = "3f2a9c1e-7b64-4d08-9e15-a0c2b7d4e6f1"
	testCallID     = "call-1"
)

func workerToolCallLine(toolCallID string) string {
	return fmt.Sprintf(`{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call","toolCallId":%q,"name":"run_command","status":"in_progress"}}}`, toolCallID)
}

func workerPermissionLine(toolCallID string) string {
	return fmt.Sprintf(`{"jsonrpc":"2.0","id":"perm-1","method":"session/request_permission","params":{"sessionId":"s1","toolCall":{"toolCallId":%q,"title":"run ls"},"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},{"optionId":"deny","name":"Deny","kind":"reject_once"}]}}`, toolCallID)
}

func TestWorkerIDFromToolCallID(t *testing.T) {
	t.Parallel()
	cases := []struct{ name, in, want string }{
		{"worker prefixed", testWorkerUUID + ":" + testCallID, testWorkerUUID},
		{"upper case uuid is lowered", "3F2A9C1E-7B64-4D08-9E15-A0C2B7D4E6F1:c", testWorkerUUID},
		{"extra colons stay in the call id", testWorkerUUID + ":call:1:x", testWorkerUUID},
		{"coordinator plain id", testCallID, ""},
		{"empty", "", ""},
		{"not a uuid", "not-a-uuid-at-all-not-a-uuid-at-all!!:c", ""},
		{"non hex uuid", "zf2a9c1e-7b64-4d08-9e15-a0c2b7d4e6f1:c", ""},
		{"empty call id", testWorkerUUID + ":", ""},
		{"uuid without colon", testWorkerUUID, ""},
		{"wrong separator", testWorkerUUID + "-call", ""},
		{"misplaced dashes", "3f2a9c1e7-b64-4d08-9e15-a0c2b7d4e6f1:c", ""},
		{"short uuid", "3f2a9c1e:call", ""},
		{"leading colon", ":" + testWorkerUUID + ":c", ""},
		{"prefixed by text", "x" + testWorkerUUID + ":c", ""},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if got := workerIDFromToolCallID(tc.in); got != tc.want {
				t.Fatalf("workerIDFromToolCallID(%q) = %q, want %q", tc.in, got, tc.want)
			}
		})
	}
}

func TestWorkerToolCallCarriesLabelAndKeepsTheFullID(t *testing.T) {
	t.Parallel()
	full := testWorkerUUID + ":" + testCallID
	n := NewNormalizer("s1")
	n.BeginTurn("t1", "")
	obs, err := n.Normalize([]byte(workerToolCallLine(full)))
	if err != nil || len(obs.Records) != 1 {
		t.Fatalf("obs = %+v, err = %v", obs, err)
	}
	meta, ok := obs.Records[0].Metadata.(transcript.ToolCallMetadata)
	if !ok || meta.WorkerID != testWorkerUUID {
		t.Fatalf("metadata = %+v, want worker id %s", obs.Records[0].Metadata, testWorkerUUID)
	}
	// A later update on the same full id updates the same item and keeps the label.
	update := `{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call_update","toolCallId":"` + full + `","status":"completed"}}}`
	upd, err := n.Normalize([]byte(update))
	if err != nil || len(upd.Records) != 0 || len(upd.Updates) != 1 {
		t.Fatalf("update obs = %+v, err = %v, want one update and no new record", upd, err)
	}
	got, ok := upd.Updates[0].After.Metadata.(transcript.ToolCallMetadata)
	if !ok || got.WorkerID != testWorkerUUID || got.Status != "succeeded" {
		t.Fatalf("updated metadata = %+v", upd.Updates[0].After.Metadata)
	}
}

func TestCoordinatorAndMalformedToolCallsCarryNoLabel(t *testing.T) {
	t.Parallel()
	for _, id := range []string{testCallID, "not-a-uuid:" + testCallID, testWorkerUUID + ":"} {
		n := NewNormalizer("s1")
		n.BeginTurn("t1", "")
		obs, err := n.Normalize([]byte(workerToolCallLine(id)))
		if err != nil || len(obs.Records) != 1 {
			t.Fatalf("id %q: obs = %+v, err = %v", id, obs, err)
		}
		if meta, ok := obs.Records[0].Metadata.(transcript.ToolCallMetadata); !ok || meta.WorkerID != "" {
			t.Fatalf("id %q: metadata = %+v, want no worker id", id, obs.Records[0].Metadata)
		}
	}
}

func TestWorkerPermissionRequestCarriesLabelAndAnswersOnTheRequestID(t *testing.T) {
	t.Parallel()
	full := testWorkerUUID + ":" + testCallID
	n := NewNormalizer("s1")
	n.BeginTurn("t1", "")
	obs, err := n.Normalize([]byte(workerPermissionLine(full)))
	if err != nil || obs.ServerRequest == nil {
		t.Fatalf("obs = %+v, err = %v", obs, err)
	}
	req := obs.ServerRequest
	if req.WorkerID != testWorkerUUID || req.ItemID != full {
		t.Fatalf("worker = %q item = %q, want %q and the full id %q", req.WorkerID, req.ItemID, testWorkerUUID, full)
	}
	s := &Session{codec: NewCodec()}
	pending := pendingServerRequest{rawID: []byte(`"perm-1"`), method: MethodSessionRequestPermission}
	raw, err := s.encodePermissionResponse(pending, vendor.Decision{Message: testPermOptionAllow})
	if err != nil {
		t.Fatal(err)
	}
	want := `{"jsonrpc":"2.0","id":"perm-1","result":{"outcome":{"outcome":"selected","optionId":"allow"}}}`
	if got := string(raw); got != want+"\n" && got != want {
		t.Fatalf("answer = %q, want %q (no worker data on the wire back)", got, want)
	}
}

func TestPlainAndMalformedPermissionRequestsCarryNoLabel(t *testing.T) {
	t.Parallel()
	for _, id := range []string{testCallID, "not-a-uuid:" + testCallID, testWorkerUUID + ":"} {
		n := NewNormalizer("s1")
		n.BeginTurn("t1", "")
		obs, err := n.Normalize([]byte(workerPermissionLine(id)))
		if err != nil || obs.ServerRequest == nil {
			t.Fatalf("id %q: obs = %+v, err = %v", id, obs, err)
		}
		if obs.ServerRequest.WorkerID != "" || obs.ServerRequest.ItemID != id {
			t.Fatalf("id %q: worker = %q item = %q", id, obs.ServerRequest.WorkerID, obs.ServerRequest.ItemID)
		}
	}
}
