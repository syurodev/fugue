//go:build realclaude

package claude

// The opt-in live check of FUG-321 against the installed claude CLI: the
// session is asked to call AskUserQuestion, the can_use_tool frame is parsed
// by the normalizer and answered with the bytes encodeControlAnswer writes,
// and the tool result the CLI reports must carry the answer. It spends one
// short haiku turn, so it is not part of the PR gates:
//
//	go run ./cmd/fuguegate exclusive -- go test -race -count=1 -tags realclaude \
//	    -run TestRealClaudeAskUserQuestion -v ./internal/vendoradapter/claude

import (
	"bufio"
	"context"
	"os/exec"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/vendor"
)

const realAskPrompt = `{"type":"user","message":{"role":"user","content":"Call the AskUserQuestion tool once with exactly one single-select question about which colour to use (header Colour, options Red and Blue). Do nothing else, then reply done."}}`

func TestRealClaudeAskUserQuestionAcceptsTheAnswer(t *testing.T) {
	binary, err := exec.LookPath("claude")
	if err != nil {
		t.Fatalf("the claude CLI is not installed: %v", err)
	}
	argv, err := BuildArgv(binary, &vendor.StartSpec{Model: "haiku"})
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 110*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, argv[0], append(argv[1:], "--permission-mode", "default", "--max-turns", "4")...)
	cmd.Dir = t.TempDir()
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
	if _, err := stdin.Write([]byte(realAskPrompt + "\n")); err != nil {
		t.Fatal(err)
	}
	n := NewNormalizer("live")
	n.BeginTurn("t1")
	sc := bufio.NewScanner(stdout)
	sc.Buffer(make([]byte, 0, 64*1024), 8<<20)
	var asked bool
	var toolResult string
	for sc.Scan() {
		line := sc.Text()
		switch {
		case strings.Contains(line, `"type":"control_request"`) && strings.Contains(line, "AskUserQuestion"):
			t.Logf("can_use_tool frame: %s", line)
			obs := feed(t, n, line)
			req := obs.ServerRequest
			if req == nil || len(req.Questions) != 1 || len(req.Questions[0].Options) < 2 {
				t.Fatalf("relayed %+v, want one parsed question", req)
			}
			asked = true
			pick := req.Questions[0].Options[1].Key
			raw, encErr := encodeControlAnswer(req.RequestID, vendor.Decision{Allow: true, Answers: map[string][]string{req.Questions[0].ID: {pick}}}, "", n.takeInboundAsk(req.RequestID))
			if encErr != nil {
				t.Fatal(encErr)
			}
			t.Logf("control_response: %s", raw)
			if _, wErr := stdin.Write(append(raw, '\n')); wErr != nil {
				t.Fatal(wErr)
			}
		case strings.Contains(line, `"tool_result"`):
			toolResult = line
		case strings.Contains(line, `"type":"result"`):
			cancel()
		}
	}
	_ = cmd.Wait()
	t.Logf("tool result frame: %s", toolResult)
	if !asked || !strings.Contains(toolResult, "Blue") && !strings.Contains(toolResult, "Red") {
		t.Fatalf("asked=%v tool result %q, want the answer in the tool result", asked, toolResult)
	}
}
