package app

import (
	"testing"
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
