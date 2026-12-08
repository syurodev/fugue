//go:build realclaude

package claude

// The opt-in probe of FUG-232 against the installed claude CLI. It spawns the
// real binary with the argv BuildArgv produces in a throwaway git repository,
// asks it to run one harmless Bash command that needs approval in default
// mode, and records whether the CLI sends can_use_tool to the host. It spends
// one short haiku turn per case, so it is not part of the PR gates:
//
//	go run ./cmd/fuguegate exclusive -- go test -race -count=1 -tags realclaude \
//	    -run TestRealClaude -v ./internal/vendoradapter/claude

import (
	"bufio"
	"context"
	"encoding/json"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/vendor"
)

const realProbePrompt = `{"type":"user","message":{"role":"user","content":"Run this exact Bash command and nothing else: touch probe.txt"}}`

type realProbeResult struct {
	asked        bool
	askedTool    string
	askedKeys    []string
	toolResult   string
	probeCreated bool
}

func TestRealClaudeAskModeSendsCanUseToolOnlyWithThePromptFlag(t *testing.T) {
	binary, err := exec.LookPath("claude")
	if err != nil {
		t.Fatalf("the claude CLI is not installed: %v", err)
	}
	argv, err := BuildArgv(binary, &vendor.StartSpec{Model: "haiku"})
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Contains(argv, "--permission-prompt-tool") {
		t.Fatalf("argv = %q, want the prompt flag", argv)
	}

	with := runRealProbe(t, argv, `{"behavior":"allow"}`)
	t.Logf("with %s: can_use_tool=%v tool=%s keys=%v probe.txt created after allow=%v",
		"--permission-prompt-tool stdio", with.asked, with.askedTool, with.askedKeys, with.probeCreated)
	if !with.asked || with.askedTool != "Bash" || !with.probeCreated {
		t.Errorf("with the flag: %+v, want a Bash can_use_tool whose allow runs the command", with)
	}
	denied := runRealProbe(t, argv, `{"behavior":"deny","message":"probe deny"}`)
	if !denied.asked || denied.probeCreated || !strings.Contains(denied.toolResult, "probe deny") {
		t.Errorf("deny answer: %+v, want the note back as the tool result and no file", denied)
	}

	// Today's argv before the fix: the same session without the flag never
	// asks the host and denies on its own.
	at := slices.Index(argv, "--permission-prompt-tool")
	without := slices.Concat(argv[:at], argv[at+2:])
	off := runRealProbe(t, without, `{"behavior":"allow"}`)
	t.Logf("without the flag: can_use_tool=%v tool_result=%q", off.asked, off.toolResult)
	if off.asked || off.probeCreated || !strings.Contains(off.toolResult, "needs approval") {
		t.Errorf("without the flag: %+v, want no can_use_tool and an approval refusal", off)
	}
}

// runRealProbe runs one session of argv and answers the first can_use_tool
// with answer (the control_response payload).
func runRealProbe(t *testing.T, argv []string, answer string) realProbeResult {
	t.Helper()
	dir := t.TempDir()
	initCmd := exec.CommandContext(t.Context(), "git", "init", "-q")
	initCmd.Dir = dir
	if out, err := initCmd.CombinedOutput(); err != nil {
		t.Fatalf("git init: %v\n%s", err, out)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 110*time.Second)
	defer cancel()
	full := append(slices.Clone(argv[1:]), "--permission-mode", "default", "--max-turns", "3")
	cmd := exec.CommandContext(ctx, argv[0], full...)
	cmd.Dir = dir
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	if _, err := stdin.Write([]byte(realProbePrompt + "\n")); err != nil {
		t.Fatal(err)
	}
	res := readRealProbe(t, bufio.NewScanner(stdout), stdin, answer)
	cancel()
	if err := cmd.Wait(); err != nil && ctx.Err() == nil {
		t.Logf("claude exit: %v", err)
	}
	_, statErr := os.Stat(filepath.Join(dir, "probe.txt"))
	res.probeCreated = statErr == nil
	return res
}

func readRealProbe(t *testing.T, sc *bufio.Scanner, stdin io.Writer, answer string) realProbeResult {
	t.Helper()
	sc.Buffer(make([]byte, 0, 64*1024), 8<<20)
	var res realProbeResult
	for sc.Scan() {
		var frame struct {
			Type      string `json:"type"`
			RequestID string `json:"request_id"`
			Request   map[string]json.RawMessage
			Message   struct {
				Content json.RawMessage `json:"content"`
			} `json:"message"`
		}
		if json.Unmarshal(sc.Bytes(), &frame) != nil {
			continue
		}
		switch frame.Type {
		case "control_request":
			var subtype, tool string
			_ = json.Unmarshal(frame.Request["subtype"], &subtype)
			_ = json.Unmarshal(frame.Request["tool_name"], &tool)
			if subtype != "can_use_tool" {
				continue
			}
			res.asked, res.askedTool = true, tool
			for key := range frame.Request {
				res.askedKeys = append(res.askedKeys, key)
			}
			slices.Sort(res.askedKeys)
			reply := `{"type":"control_response","response":{"subtype":"success","request_id":"` + frame.RequestID + `","response":` + answer + `}}`
			if _, err := stdin.Write([]byte(reply + "\n")); err != nil {
				t.Fatal(err)
			}
		case "user":
			if text := string(frame.Message.Content); strings.Contains(text, "tool_result") {
				res.toolResult = text
			}
		case "result":
			return res
		}
	}
	return res
}
