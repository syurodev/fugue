package claude

// FUG-617: the vectors the Rust port (core/crates/claude) is checked against.
// The frames come from testdata/rust/scenarios.json and testdata/system; this
// host produces what each one normalizes into and what it writes back.
// Regenerate with -update.

import (
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/vendor"
)

type rustAnswer struct {
	RequestID    string              `json:"request_id"`
	Allow        bool                `json:"allow"`
	Message      string              `json:"message"`
	Answers      map[string][]string `json:"answers"`
	Cancelled    bool                `json:"cancelled"`
	Failed       bool                `json:"failed"`
	AllowSession bool                `json:"allow_session"`
}

type rustScenario struct {
	Name    string       `json:"name"`
	Lines   []string     `json:"lines"`
	Answers []rustAnswer `json:"answers"`
}

type rustResult struct {
	Name     string                  `json:"name"`
	Lines    []string                `json:"lines"`
	Answers  []rustAnswer            `json:"answers"`
	Steps    []replayStep            `json:"steps"`
	Requests []*vendor.ServerRequest `json:"requests"`
	Wrote    []string                `json:"wrote"`
}

type rustVectors struct {
	Scenarios []rustResult      `json:"scenarios"`
	Frames    map[string]string `json:"frames"`
}

func rustReplay(t *testing.T, sc *rustScenario) rustResult {
	t.Helper()
	n := NewNormalizer("session-1")
	n.BeginTurn("turn-1")
	var golden goldenFile
	out := rustResult{Name: sc.Name, Lines: sc.Lines, Answers: sc.Answers}
	for i, line := range sc.Lines {
		obs, err := n.Normalize([]byte(line))
		if err != nil {
			t.Fatalf("%s line %d: %v", sc.Name, i+1, err)
		}
		if obs.Init != nil {
			// The command list is shared with the normalizer, which edits it
			// on a later frame: keep what was announced here.
			init := *obs.Init
			init.SlashCommands = slices.Clone(init.SlashCommands)
			obs.Init = &init
		}
		replayObservation(&golden, &obs, i+1)
		if obs.ServerRequest != nil {
			out.Requests = append(out.Requests, obs.ServerRequest)
		}
	}
	out.Steps = golden.Steps
	for _, a := range sc.Answers {
		d := vendor.Decision{
			Allow: a.Allow, Message: a.Message, Answers: a.Answers,
			Cancelled: a.Cancelled, AllowSession: a.AllowSession,
		}
		if a.Failed {
			d.Error = os.ErrClosed
		}
		raw, err := encodeControlAnswer(a.RequestID, d, n.takeInboundSuggestions(a.RequestID), n.takeInboundAsk(a.RequestID))
		if err != nil {
			t.Fatalf("%s answer %s: %v", sc.Name, a.RequestID, err)
		}
		out.Wrote = append(out.Wrote, string(raw))
	}
	return out
}

// rustFrames are the lines written to the CLI, by name.
func rustFrames(t *testing.T) map[string]string {
	t.Helper()
	text := "a <b> & \"c\" \u2028\n\u00e9"
	attachments := []vendor.Attachment{
		{Name: "p.png", MediaType: "image/webp", Data: []byte{0, 1, 2, 250}},
		{Name: "d.pdf", MediaType: http.DetectContentType([]byte("%PDF-")), Data: []byte("%PDF-")},
	}
	level := levelHigh
	control := func(id string, request any) any {
		return wireControlEnvelope{Type: controlRequestFrame, RequestID: id, Request: request}
	}
	values := map[string]any{
		"interrupt":         control("req-interrupt-turn-1", wireControlSubtype{Subtype: controlInterrupt}),
		"interrupt_queued":  control("req-interrupt-1", wireInterruptQueuedRequest{Subtype: controlInterrupt, CancelQueued: true}),
		"mode":              control("req-mode-1", wireModeSubtype{Subtype: "set_permission_mode", Mode: modePlan}),
		"model":             control("req-model-1", wireSetModelRequest{Subtype: controlSetModel, Model: "opus[1m]"}),
		"model_default":     control("req-model-2", wireSetModelRequest{Subtype: controlSetModel}),
		"usage":             control("req-usage-1", wireControlSubtype{Subtype: controlGetContextUsage}),
		"cancel_async":      control("req-task-1", wireCancelAsyncRequest{Subtype: "cancel_async_message", UUID: "u"}),
		"stop_task":         control("req-task-2", wireTaskIDRequest{Subtype: "stop_task", TaskID: "t<1>"}),
		"background":        control("req-task-3", wireToolUseIDRequest{Subtype: "background_tasks", ToolUseID: "toolu"}),
		"title":             control("req-title-1", wireGenerateTitleRequest{Subtype: "generate_session_title", Description: text, Persist: true}),
		"effort":            control("req-effort-1", wireApplyFlagSettings{Subtype: "apply_flag_settings", Settings: wireFlagSettings{EffortLevel: &level}}),
		"effort_default":    control("req-effort-2", wireApplyFlagSettings{Subtype: "apply_flag_settings"}),
		"settings":          control("req-effort-3", wireControlSubtype{Subtype: "get_settings"}),
		"mcp_status":        control("req-mcp-1", wireControlSubtype{Subtype: "mcp_status"}),
		"mcp_reconnect":     control("req-mcp-2", wireMcpNameRequest{Subtype: "mcp_reconnect", Name: "s"}),
		"mcp_toggle":        control("req-mcp-3", wireMcpToggleRequest{Subtype: "mcp_toggle", Name: "s"}),
		"mcp_authenticate":  control("req-mcp-4", wireMcpNameRequest{Subtype: "mcp_authenticate", Name: "s"}),
		"mcp_callback":      control("req-mcp-5", wireMcpCallbackRequest{Subtype: "mcp_oauth_callback_url", Name: "s", CallbackURL: "http://h/?a=1&b=2"}),
		"initialize":        control("req-init-1", wireControlSubtype{Subtype: "initialize"}),
		"user_empty_text":   wireUserMessage{Type: roleUser, Message: wireUserMessagePayload{Role: roleUser, Content: userContent("", attachments[:1])}},
		"user_no_content":   wireUserMessage{Type: roleUser, UUID: "u0", Message: wireUserMessagePayload{Role: roleUser, Content: userContent("", nil)}},
		"user_with_content": wireUserMessage{Type: roleUser, UUID: "u1", Message: wireUserMessagePayload{Role: roleUser, Content: userContent(text, attachments)}},
	}
	frames := map[string]string{}
	for name, value := range values {
		raw, err := json.Marshal(value)
		if err != nil {
			t.Fatal(err)
		}
		frames[name] = string(raw)
	}
	return frames
}

func TestRustParityVectorsAreCurrent(t *testing.T) {
	t.Parallel()
	var input struct {
		Scenarios []rustScenario `json:"scenarios"`
	}
	if err := json.Unmarshal(readFile(t, filepath.Join("testdata", "rust", "scenarios.json")), &input); err != nil {
		t.Fatal(err)
	}
	system, err := filepath.Glob(filepath.Join("testdata", "system", "*.json"))
	if err != nil || len(system) == 0 {
		t.Fatalf("no system frames: %v", err)
	}
	for _, path := range system {
		line := strings.TrimSpace(string(readFile(t, path)))
		input.Scenarios = append(input.Scenarios, rustScenario{Name: "system/" + filepath.Base(path), Lines: []string{line}})
	}
	got := rustVectors{Frames: rustFrames(t)}
	for i := range input.Scenarios {
		got.Scenarios = append(got.Scenarios, rustReplay(t, &input.Scenarios[i]))
	}
	encoded, err := json.MarshalIndent(got, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join("testdata", "rust", "vectors.json")
	if goldensRequested() {
		if err := os.WriteFile(path, append(encoded, '\n'), 0o600); err != nil {
			t.Fatal(err)
		}
		return
	}
	var want, current any
	if err := json.Unmarshal(readFile(t, path), &want); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(encoded, &current); err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(want, current); diff != "" {
		t.Errorf("the vectors are stale (-file +current):\n%s", diff)
	}
}
