package app

import (
	"encoding/json"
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
