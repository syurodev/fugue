package claude

// FUG-188: inbound control requests and nested subagent attribution. The
// CLI's can_use_tool and request_user_dialog are relayed verbatim through
// the interaction owner and answered with the user's own choice as a
// control_response on stdin (VR-05); nested events are attributed to the
// Task subagent item they belong to without entering the item stream.

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

// inboundRequestID is the request id the turn fake's inbound frames carry;
// the Resolve tests answer it and the fake records the answer frame.
const inboundRequestID = "req-cli-1"

func TestInboundCanUseToolRelaysVerbatim(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, `{"type":"control_request","request_id":"req-cli-1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu-1","input":{"command":"rm -rf build"},"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash"}],"destination":"settings"}]}}`)
	req := obs.ServerRequest
	if req == nil {
		t.Fatal("no server request relayed")
	}
	want := vendor.ServerRequest{
		RequestID: inboundRequestID,
		TurnID:    "t1",
		ItemID:    "toolu-1",
		Method:    controlMethodCanUseTool,
		Kind:      vendor.ServerRequestConfirm,
		Summary:   "Bash",
		Detail:    `{"command":"rm -rf build"}`,
		Options:   []string{controlAllow, controlAllowSession, controlDeny},
		OptionDetails: []vendor.ServerRequestOption{
			{ID: controlAllow, Name: "Allow"},
			{ID: controlAllowSession, Name: "Allow for session", Kind: sessionScopeHint},
			{ID: controlDeny, Name: "Deny"},
		},
	}
	if diff := cmp.Diff(want, *req); diff != "" {
		t.Fatalf("relayed request (-want +got):\n%s", diff)
	}
	// The suggestions wait for the answer, which scopes them to the session.
	if got := n.takeInboundSuggestions(inboundRequestID); got != `[{"type":"addRules","rules":[{"toolName":"Bash"}],"destination":"settings"}]` {
		t.Fatalf("stored suggestions = %q", got)
	}
}

// TestInboundWithoutSuggestionsOffersNoSessionGrant pins the graceful
// degradation: a request the vendor sends without suggestions offers
// allow-once and deny only.
func TestInboundWithoutSuggestionsOffersNoSessionGrant(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, `{"type":"control_request","request_id":"req-cli-6","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu-6","input":{}}}`)
	req := obs.ServerRequest
	if req == nil {
		t.Fatal("no server request relayed")
	}
	if diff := cmp.Diff([]string{controlAllow, controlDeny}, req.Options); diff != "" {
		t.Fatalf("options without suggestions (-want +got):\n%s", diff)
	}
	if got := n.takeInboundSuggestions("req-cli-6"); got != "" {
		t.Fatalf("stored suggestions = %q, want none", got)
	}
}

// TestInboundInteractionToolIsAQuestion pins the requires_user_interaction
// rule: a tool whose card is the person's answer is relayed as a question
// and never as an allow/deny permission.
func TestInboundInteractionToolIsAQuestion(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, `{"type":"control_request","request_id":"req-cli-2","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","tool_use_id":"toolu-2","input":{"questions":[]},"requires_user_interaction":true}}`)
	req := obs.ServerRequest
	if req == nil || req.Kind != vendor.ServerRequestQuestion {
		t.Fatalf("relayed request %+v, want a question", req)
	}
}

func TestInboundUserDialogRelaysAsAQuestion(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, `{"type":"control_request","request_id":"req-cli-3","request":{"subtype":"request_user_dialog","tool_use_id":"toolu-3","dialog":{"kind":"ask_user_question","questions":[{"question":"Which database?"}]}}}`)
	req := obs.ServerRequest
	if req == nil {
		t.Fatal("no server request relayed")
	}
	if req.Kind != vendor.ServerRequestQuestion || req.Method != controlMethodUserDialog || req.Summary != inboundDialogSummary {
		t.Fatalf("relayed dialog = %+v", req)
	}
	if req.Detail != `{"kind":"ask_user_question","questions":[{"question":"Which database?"}]}` {
		t.Fatalf("dialog detail = %q, want the verbatim dialog", req.Detail)
	}
}

func TestInboundControlMalformedOrUnknownStaysUnsupported(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	for _, tc := range []struct{ line, want string }{
		{`{"type":"control_request","request":{"subtype":"can_use_tool","tool_name":"Bash"}}`, "control_request"},
		{`{"type":"control_request","request_id":"req-cli-4","request":{"subtype":"hook_callback","hook_id":"h-1"}}`, "control_request/hook_callback"},
	} {
		obs := feed(t, n, tc.line)
		if label, ok := vendor.UnsupportedNoticeLabel(obs.Records); !ok || label != tc.want {
			t.Fatalf("%s label = (%q,%v), want %q", tc.line, label, ok, tc.want)
		}
		if obs.ServerRequest != nil {
			t.Fatalf("%s produced a relayed request", tc.line)
		}
	}
}

// TestInboundOversizedSubjectStaysUnsupported pins the fail-closed rule: a
// subject too large to relay is never relayed truncated.
func TestInboundOversizedSubjectStaysUnsupported(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	big := strings.Repeat("a", maxInboundDetailBytes+len(`{"command":""}`))
	line := fmt.Sprintf(`{"type":"control_request","request_id":"req-cli-5","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu-5","input":{"command":%q}}}`, big)
	obs := feed(t, n, line)
	if label, ok := vendor.UnsupportedNoticeLabel(obs.Records); !ok || label != "control_request/can_use_tool" {
		t.Fatalf("label = (%q,%v), want the can_use_tool notice", label, ok)
	}
	if obs.ServerRequest != nil {
		t.Fatal("an oversized subject was relayed")
	}
}

// TestResolveAnswerShapes pins the control_response frames the adapter
// writes for each decision.
func TestResolveAnswerShapes(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name        string
		decision    vendor.Decision
		suggestions string
		wantSub     string
		wantJSON    string
	}{
		{"allow", vendor.Decision{Allow: true}, "", controlResponseSuccess, `{"behavior":"allow"}`},
		{"session grant scopes the vendor's suggestions", vendor.Decision{Allow: true, AllowSession: true}, `[{"type":"addRules","rules":[{"toolName":"Bash"}],"destination":"settings"}]`, controlResponseSuccess, `{"behavior":"allow","updatedPermissions":[{"destination":"session","rules":[{"toolName":"Bash"}],"type":"addRules"}]}`},
		{"session grant without suggestions degrades to the plain allow", vendor.Decision{Allow: true, AllowSession: true}, "", controlResponseSuccess, `{"behavior":"allow"}`},
		{"deny with the user's note", vendor.Decision{Message: "use the sandbox instead"}, "", controlResponseSuccess, `{"behavior":"deny","message":"use the sandbox instead"}`},
		{"dialog answers", vendor.Decision{Allow: true, Answers: map[string][]string{"db": {"Postgres"}}}, "", controlResponseSuccess, `{"behavior":"allow","answers":{"db":["Postgres"]}}`},
	} {
		raw, err := encodeControlAnswer(inboundRequestID, tc.decision, tc.suggestions)
		if err != nil {
			t.Fatalf("%s: %v", tc.name, err)
		}
		var frame struct {
			Type     string `json:"type"`
			Response struct {
				Subtype   string          `json:"subtype"`
				RequestID string          `json:"request_id"`
				Error     string          `json:"error"`
				Payload   json.RawMessage `json:"response"`
			} `json:"response"`
		}
		if json.Unmarshal(raw, &frame) != nil {
			t.Fatalf("%s: frame %s is not JSON", tc.name, raw)
		}
		if frame.Type != controlResponseFrame || frame.Response.Subtype != tc.wantSub || frame.Response.RequestID != inboundRequestID || string(frame.Response.Payload) != tc.wantJSON {
			t.Fatalf("%s: frame = %s, want subtype %s payload %s", tc.name, raw, tc.wantSub, tc.wantJSON)
		}
	}
	for _, tc := range []struct {
		name     string
		decision vendor.Decision
		wantErr  string
	}{
		{"cancelled", vendor.Decision{Cancelled: true}, cancelledAnswerText},
		{"host error", vendor.Decision{Error: errcode.New(errcode.FailedPrecondition, "unavailable")}, "claude control request failed"},
	} {
		raw, err := encodeControlAnswer(inboundRequestID, tc.decision, "")
		if err != nil {
			t.Fatalf("%s: %v", tc.name, err)
		}
		if !strings.Contains(string(raw), `"subtype":"error"`) || !strings.Contains(string(raw), tc.wantErr) {
			t.Fatalf("%s: frame = %s, want an error response with %q", tc.name, raw, tc.wantErr)
		}
	}
}

// startInboundSession starts a session on the turn fake, sends one message
// and returns the session with the fake's working directory and the relayed
// inbound request.
func startInboundSession(t *testing.T, configDir string) (*Session, string, vendor.ServerRequest) {
	t.Helper()
	ctx := t.Context()
	cwd := t.TempDir()
	adapter := NewAdapter(nil, WithBinary(fakeClaudeExe(t)))
	sess, err := adapter.Start(ctx, &vendor.StartSpec{
		Cwd: cwd, Home: vendor.AccountHome{ConfigDir: configDir}, SessionID: "session-test-inbound",
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	t.Cleanup(func() { closeSession(t, ctx, sess) })
	claude := asClaudeSession(t, sess)
	if _, err := claude.Send(ctx, vendor.Input{Text: "trigger the ask"}); err != nil {
		t.Fatalf("Send: %v", err)
	}
	var req *vendor.ServerRequest
	testutil.Spin(t, "the inbound control request to arrive", func() bool {
		select {
		case obs := <-claude.Observations():
			if obs.ServerRequest != nil {
				req = obs.ServerRequest
				return true
			}
		default:
		}
		return false
	})
	return claude, cwd, *req
}

func TestInboundCanUseToolRoundTrip(t *testing.T) {
	t.Parallel()
	sess, cwd, req := startInboundSession(t, fakeControlTurnConfigDir)
	if req.Method != controlMethodCanUseTool || req.Kind != vendor.ServerRequestConfirm || req.Summary != "Bash" {
		t.Fatalf("relayed request = %+v", req)
	}
	if diff := cmp.Diff([]string{controlAllow, controlAllowSession, controlDeny}, req.Options); diff != "" {
		t.Fatalf("relayed options (-want +got):\n%s", diff)
	}
	if err := sess.Resolve(t.Context(), vendor.ApprovalRef{ID: req.RequestID}, vendor.Decision{Allow: true, AllowSession: true}); err != nil {
		t.Fatalf("Resolve: %v", err)
	}
	// The write returns when the pipe accepted the line; the fake records it
	// only when its reader gets there, so the test waits for the frame.
	recording := spinForRecording(t, cwd, `"request_id":"req-cli-1"`)
	if !strings.Contains(recording, `"type":"control_response"`) {
		t.Fatalf("recorded stdin misses the answer frame")
	}
	if !strings.Contains(recording, `"updatedPermissions":[{"destination":"session","rules":[{"toolName":"Bash"}],"type":"addRules"}]`) {
		t.Fatalf("recorded stdin misses the session-scoped payload")
	}
	// A replayed answer fails typed instead of writing twice.
	err := sess.Resolve(t.Context(), vendor.ApprovalRef{ID: req.RequestID}, vendor.Decision{Allow: true})
	if errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("replayed Resolve = %v, want failed_precondition", err)
	}
}

// spinForRecording polls the fake's stdin recording until it contains the
// fragment: the fake process records on its own schedule.
func spinForRecording(t *testing.T, cwd, fragment string) string {
	t.Helper()
	var recording string
	testutil.Spin(t, "the fake to record the answer frame", func() bool {
		raw, err := os.ReadFile(filepath.Clean(filepath.Join(cwd, fakeControlStdinFile)))
		if err != nil {
			return false
		}
		recording = string(raw)
		return strings.Contains(recording, fragment)
	})
	return recording
}

func TestInboundDialogRoundTrip(t *testing.T) {
	t.Parallel()
	sess, cwd, req := startInboundSession(t, fakeControlDialogConfigDir)
	if req.Kind != vendor.ServerRequestQuestion || req.Method != controlMethodUserDialog {
		t.Fatalf("relayed dialog = %+v", req)
	}
	decision := vendor.Decision{Allow: true, Answers: map[string][]string{"db": {"Postgres"}}}
	if err := sess.Resolve(t.Context(), vendor.ApprovalRef{ID: req.RequestID}, decision); err != nil {
		t.Fatalf("Resolve: %v", err)
	}
	recording := spinForRecording(t, cwd, `"answers":{"db":["Postgres"]}`)
	if !strings.Contains(recording, `"request_id":"req-cli-1"`) {
		t.Fatalf("recorded stdin misses the dialog answer")
	}
}

func TestResolveOnClosedSessionFailsClosed(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	adapter := NewAdapter(nil, WithBinary(fakeClaudeExe(t)))
	sess, err := adapter.Start(ctx, &vendor.StartSpec{
		Cwd: t.TempDir(), Home: vendor.AccountHome{ConfigDir: fakeControlOKConfigDir}, SessionID: "session-test-resolve-closed",
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	claude := asClaudeSession(t, sess)
	closeSession(t, ctx, sess)
	if err := claude.Resolve(ctx, vendor.ApprovalRef{ID: inboundRequestID}, vendor.Decision{Allow: true}); !errors.Is(err, vendor.ErrSessionClosed) {
		t.Fatalf("Resolve after close = %v, want ErrSessionClosed", err)
	}
	if err := claude.Resolve(ctx, vendor.ApprovalRef{}, vendor.Decision{Allow: true}); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("Resolve without an id = %v, want invalid_argument", err)
	}
}

// TestNestedFramesAttributeToTheSubagent pins nested subagent attribution:
// nested frames under a known Subagent item ride the observation with the
// parent Task item and emit child records tagged with its ID, while unknown
// parents stay counted only.
func TestNestedFramesAttributeToTheSubagent(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("task-1", toolTask, `{"subagent_type":"worker","description":"scan the tree"}`))
	obs := feed(t, n, `{"type":"assistant","parent_tool_use_id":"task-1","session_id":"s","message":{"id":"m-1","model":"claude-sonnet-5-5","content":[{"type":"text","text":"scanning"}]}}`)
	if obs.Nested != 1 || obs.Subagent == nil || obs.Subagent.ParentItemID != "task-1" || obs.Subagent.Events != 1 {
		t.Fatalf("first nested event = (nested %d, subagent %+v)", obs.Nested, obs.Subagent)
	}
	if len(obs.Records) != 1 || obs.Records[0].Kind != transcript.AssistantMessage {
		t.Fatalf("nested events became %d records, want 1 assistant_message", len(obs.Records))
	}
	if meta := metaOf[transcript.AssistantMessageMetadata](t, obs.Records[0].Metadata); meta.TaskID != "task-1" {
		t.Fatalf("child task_id = %q, want task-1", meta.TaskID)
	}
	obs = feed(t, n, `{"type":"tool_progress","parent_tool_use_id":"task-1"}`)
	if obs.Subagent == nil || obs.Subagent.Events != 2 || len(obs.Records) != 0 {
		t.Fatalf("second nested event = (subagent %+v, records %d), want events=2, records=0", obs.Subagent, len(obs.Records))
	}
}

func TestNestedFrameUnknownParentStaysCountedOnly(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, `{"type":"assistant","parent_tool_use_id":"task-unknown","session_id":"s","message":{"id":"m-2","content":[{"type":"text","text":"orphan"}]}}`)
	if obs.Nested != 1 || obs.Subagent != nil || len(obs.Records) != 0 {
		t.Fatalf("unknown parent = (nested %d, subagent %+v, records %d)", obs.Nested, obs.Subagent, len(obs.Records))
	}
}

func TestInboundSuggestionsBoundedAndCleared(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	for i := range maxInboundSuggestions + 10 {
		id := fmt.Sprintf("req-%d", i)
		feed(t, n, fmt.Sprintf(`{"type":"control_request","request_id":%q,"request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"pwd"},"permission_suggestions":[{"type":"addRules","behavior":"allow"}]}}`, id))
	}
	if got := n.takeInboundSuggestions("req-0"); got != "" {
		t.Fatalf("oldest abandoned entry was not evicted: got %q", got)
	}
	newestID := fmt.Sprintf("req-%d", maxInboundSuggestions+9)
	if got := n.takeInboundSuggestions(newestID); got == "" {
		t.Fatalf("newest entry %s was evicted prematurely", newestID)
	}
	n.clearInboundSuggestions()
	secondNewestID := fmt.Sprintf("req-%d", maxInboundSuggestions+8)
	if got := n.takeInboundSuggestions(secondNewestID); got != "" {
		t.Fatalf("clearInboundSuggestions left entry %s: %q", secondNewestID, got)
	}
}
