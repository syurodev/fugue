package app

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"
)

func TestApproveDisplayInputPicksCommandOrFilePathOnly(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name, input, want string
	}{
		{"command", `{"command":"git push origin main"}`, "git push origin main"},
		{"file path", `{"file_path":"/tmp/a.go","content":"x"}`, "/tmp/a.go"},
		{"command wins over file path", `{"file_path":"/tmp/a","command":"ls"}`, "ls"},
		{"empty command falls to file path", `{"command":"  ","file_path":"/tmp/a"}`, "/tmp/a"},
		{"missing fields", `{"pattern":"x"}`, `{"pattern":"x"}`},
		{"non string command", `{"command":["ls"]}`, `{"command":["ls"]}`},
		{"not an object", `["a"]`, `["a"]`},
		{"scalar", `7`, `7`},
		{"key case differs", `{"Command":"echo fake"}`, `{"Command":"echo fake"}`},
		{"upper case file path", `{"FILE_PATH":"/fake"}`, `{"FILE_PATH":"/fake"}`},
		{"malformed", `{"command":`, `{"command":`},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if got := approveDisplayInput(tc.input); got != tc.want {
				t.Fatalf("approveDisplayInput(%s) = %q, want %q", tc.input, got, tc.want)
			}
		})
	}
}

func TestBuildApproveSpecLabelsTheToolAndKeepsTheInputVerbatim(t *testing.T) {
	t.Parallel()
	req, err := parseApproveArgs([]byte(`{"tool_name":"Edit","tool_use_id":"tu-1","input":{ "file_path" : "/w/a.go", "old":"x" }}`))
	if err != nil {
		t.Fatal(err)
	}
	spec := buildApproveSpec("sess", "turn", "op", req)
	if spec.Binding.ToolName != "Edit" || spec.Risk != "" {
		t.Fatalf("binding tool = %q risk = %q, want Edit and no invented risk", spec.Binding.ToolName, spec.Risk)
	}
	if spec.Summary != "Edit: /w/a.go" {
		t.Fatalf("summary = %q, want the file path under the tool name", spec.Summary)
	}
	if diff := cmp.Diff(`{"file_path":"/w/a.go","old":"x"}`, spec.Detail); diff != "" {
		t.Fatalf("detail is not the verbatim compact input (-want +got):\n%s", diff)
	}
	if !json.Valid([]byte(spec.Detail)) {
		t.Fatal("detail must stay valid JSON")
	}
}

func TestParseApproveArgsRejectsAToolNameThatCouldSpoofTheHeader(t *testing.T) {
	t.Parallel()
	cases := map[string]string{
		"too long":    strings.Repeat("a", approveMaxToolNameBytes+1),
		"newline":     "Bash\nEdit",
		"carriage":    "Bash\rEdit",
		"nul":         "Bash\u0000",
		"escape":      "Bash\u001b[2J",
		"rlo":         "Bash\u202eEdit",
		"lre":         "\u202aBash",
		"isolate":     "Bash\u2066",
		"pop isolate": "Bash\u2069",
		"lrm":         "Bash\u200e",
		"rlm":         "Bash\u200f",
	}
	for name, tool := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			args, err := json.Marshal(map[string]string{"tool_name": tool, "tool_use_id": "tu-1"})
			if err != nil {
				t.Fatal(err)
			}
			if _, err := parseApproveArgs(args); err == nil {
				t.Fatalf("parseApproveArgs accepted tool_name %q", tool)
			}
		})
	}
	okName := strings.Repeat("a", approveMaxToolNameBytes)
	if _, err := parseApproveArgs([]byte(`{"tool_name":"` + okName + `","tool_use_id":"tu-1"}`)); err != nil {
		t.Fatalf("parseApproveArgs rejected a %d byte tool_name: %v", approveMaxToolNameBytes, err)
	}
	if _, err := parseApproveArgs([]byte(`{"tool_name":"mcp__srv__tool-é","tool_use_id":"tu-1"}`)); err != nil {
		t.Fatalf("parseApproveArgs rejected an ordinary tool name: %v", err)
	}
}
