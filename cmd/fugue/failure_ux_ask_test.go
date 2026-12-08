package main

import (
	"context"
	"encoding/json"
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/pkg/client"
)

const (
	failureUXAskAllow        = "allow"
	failureUXAskAllowSession = "allow_session"
	failureUXAskDeny         = "deny"
	failureUXAskBash         = "Bash"
	failureUXAskDone         = "mcp__fugue__fugue_task_done"
	// failureUXAskCancel is a bridge tool that did not opt in to run without
	// asking, so the CLI asks for it.
	failureUXAskCancel = "mcp__fugue__fugue_memory_write"
	// failureUXAskPromptFlag and failureUXAskAllowFlag are the argv the real
	// CLI reads (FUG-232, measured on 2.1.339): it sends can_use_tool only
	// with the first and never asks for a tool the second lists by exact name.
	failureUXAskPromptFlag   = "--permission-prompt-tool"
	failureUXAskAllowFlag    = "--allowedTools"
	failureUXAskCancelMarker = "FAILUX_ASK_CANCEL"
	failureUXAskCancelValue  = "cancel"
	failureUXAskSuggestion   = `[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"touch:*"}],"behavior":"allow","destination":"localSettings"}]`
	failureUXAskAnswered     = "ask answered: "
)

// askScript plays the permission asks of a member in default mode the way the
// real CLI does: a Bash call needs approval, and so would the Fugue bridge
// tool unless the argv pre-allows it. Without --permission-prompt-tool stdio
// the CLI never asks the host and denies on its own.
type askScript struct {
	started bool
	// cancelToo adds a second ask, for a bridge tool that is not pre-approved.
	cancelToo bool
	// waiting is the tool a can_use_tool request is outstanding for.
	waiting string
}

// play reacts to one stdin line and reports whether it handled it.
func (a *askScript) play(args []string, line string) bool {
	switch {
	case a.waiting != "" && strings.Contains(line, `"type":"control_response"`):
		tool := a.waiting
		a.waiting = ""
		a.answered(args, tool, controlBehavior(line))
		return true
	case !a.started && strings.Contains(line, failureUXAskMarker):
		a.started = true
		a.cancelToo = strings.Contains(line, failureUXAskCancelMarker)
		a.request(args, failureUXAskBash, "touch probe.txt")
		return true
	}
	return false
}

func (a *askScript) request(args []string, tool, command string) {
	if allowsTool(args, tool) {
		a.answered(args, tool, "allow")
		return
	}
	if !hasFlagValue(args, failureUXAskPromptFlag, "stdio") {
		a.answered(args, tool, "denied_without_host")
		return
	}
	a.waiting = tool
	input, err := json.Marshal(map[string]string{"command": command})
	if err != nil {
		os.Exit(1)
	}
	emitFailureUXLine(`{"type":"control_request","request_id":"ask-` + tool + `","request":{"subtype":"can_use_tool",` +
		`"tool_name":"` + tool + `","input":` + string(input) + `,"tool_use_id":"toolu_` + tool + `",` +
		`"permission_suggestions":` + failureUXAskSuggestion + `}}`)
}

// answered records what the vendor got for tool, then moves on: the Bash
// answer leads to the task report, which asks too unless the argv allows it.
func (a *askScript) answered(args []string, tool, behavior string) {
	emitFailureUXText(failureUXAskAnswered + tool + "=" + behavior)
	if tool == failureUXAskDone {
		emitFailureUXLine(`{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn","num_turns":1,` +
			`"session_id":"` + failureUXSessionLine + `","result":"done"}`)
		return
	}
	if tool == failureUXAskBash && a.cancelToo {
		a.request(args, failureUXAskCancel, "")
		return
	}
	if !allowsTool(args, failureUXAskDone) {
		a.request(args, failureUXAskDone, "")
		return
	}
	if err := os.WriteFile("README.md", []byte("seed\nasked\n"), 0o600); err != nil {
		os.Exit(1)
	}
	emitFailureUXText("fugue_task_done: " + callBridgeTool(args, "fugue_task_done", `{"summary":"finished","status":"succeeded"}`))
	emitFailureUXLine(`{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn","num_turns":1,` +
		`"session_id":"` + failureUXSessionLine + `","result":"done"}`)
}

// allowsTool reports whether the argv lists tool by exact name after
// --allowedTools; the flag takes every value up to the next flag.
func allowsTool(args []string, tool string) bool {
	at := slices.Index(args, failureUXAskAllowFlag)
	if at < 0 {
		return false
	}
	for _, arg := range args[at+1:] {
		if strings.HasPrefix(arg, "--") {
			return false
		}
		if arg == tool {
			return true
		}
	}
	return false
}

func hasFlagValue(args []string, flag, value string) bool {
	i := slices.Index(args, flag)
	return i >= 0 && i+1 < len(args) && args[i+1] == value
}

// controlBehavior reads the behavior of the host's can_use_tool answer.
func controlBehavior(line string) string {
	var frame struct {
		Response struct {
			Subtype  string `json:"subtype"`
			Response struct {
				Behavior string `json:"behavior"`
			} `json:"response"`
		} `json:"response"`
	}
	if json.Unmarshal([]byte(line), &frame) != nil || frame.Response.Subtype != "success" {
		return "error"
	}
	return frame.Response.Response.Behavior
}

// TestFailureUXAskModeMemberRelaysItsToolPromptOverARealHost is the FUG-232
// row: an ask-mode member's tool call that needs approval becomes an approval
// card (the CLI asks only because the argv carries --permission-prompt-tool
// stdio), the user's answer reaches the vendor, and the Fugue bridge tool
// fugue_task_done is pre-allowed, so it raises no card of its own.
func TestFailureUXAskModeMemberRelaysItsToolPromptOverARealHost(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct{ option, wantBehavior string }{
		{failureUXAskAllow, failureUXAskAllow},
		{failureUXAskAllowSession, failureUXAskAllow},
		{failureUXAskDeny, failureUXAskDeny},
	} {
		t.Run(tc.option, func(t *testing.T) {
			t.Parallel()
			runAskModeMember(t, tc.option, tc.wantBehavior, "FAILUX_PROPOSE;members=1;ask=1;")
		})
	}
	// A bridge tool that did not opt in asks like any vendor tool, while
	// fugue_task_done, which did, still never does.
	t.Run("unlisted bridge tool asks", func(t *testing.T) {
		t.Parallel()
		runAskModeMember(t, failureUXAskAllow, failureUXAskAllow, "FAILUX_PROPOSE;members=1;ask=cancel;")
	})
}

func runAskModeMember(t *testing.T, option, wantBehavior, prompt string) {
	t.Helper()
	h := startE2EHostWith(t, &e2eHostOptions{bridge: true})
	ctx := failureUXCtx(t)
	_, _ = startFailureUXLead(t, ctx, h.client, failureUXRepo(t), prompt)
	teamID := approveFailureUXProposal(t, ctx, h.client)
	var member client.TaskNode
	testutil.Spin(t, "member running", func() bool {
		_, members := failureUXMembers(t, ctx, h.client, teamID)
		if len(members) != 1 || members[0].SessionID == "" {
			return false
		}
		member = members[0]
		return true
	})

	card := awaitSessionCard(t, ctx, h.client, member.SessionID)
	if card.Summary != failureUXAskBash || !strings.Contains(card.Detail, "touch probe.txt") {
		t.Fatalf("approval card = %+v, want the Bash call verbatim", card)
	}
	offered := make([]string, 0, len(card.Options))
	for _, opt := range card.Options {
		offered = append(offered, opt.ID)
	}
	if want := []string{failureUXAskAllow, failureUXAskAllowSession, failureUXAskDeny}; !slices.Equal(offered, want) {
		t.Fatalf("offered options = %v, want %v", offered, want)
	}
	answerAskCard(t, ctx, h.client, &card, option)

	awaitFailureUXText(t, ctx, h.client, member.SessionID, failureUXAssistant, failureUXAskAnswered+failureUXAskBash+"="+wantBehavior)
	if strings.Contains(prompt, "ask=cancel") {
		answerUnlistedBridgeToolCard(t, ctx, h.client, member.SessionID)
	}
	done := awaitFailureUXText(t, ctx, h.client, member.SessionID, failureUXAssistant, "fugue_task_done: ")
	if strings.Contains(done, "error") || strings.Contains(done, failureUXAskAnswered) {
		t.Fatalf("task report = %q, want it recorded", done)
	}
	pending, err := h.client.ListPendingInteractions(ctx)
	if err != nil || len(pending.Requests) != 0 {
		t.Fatalf("pending after the report = (%+v, %v), want none: fugue_task_done never asks", pending.Requests, err)
	}
}

// answerAskCard picks one option of a relayed vendor permission card.
func answerAskCard(t *testing.T, ctx context.Context, c *client.Client, card *client.PendingInteraction, option string) {
	t.Helper()
	if _, err := c.AnswerInteraction(ctx, &client.AnswerInteractionInput{
		CommandID: "failux-ask-answer-" + card.RequestID, RequestID: card.RequestID, Incarnation: card.Incarnation,
		Outcome: client.InteractionOutcomeAnswered, OptionID: option,
	}); err != nil {
		t.Fatalf("answer the card with %s: %v", option, err)
	}
}

// awaitSessionCard waits for the first pending approval of one session.
func awaitSessionCard(t *testing.T, ctx context.Context, c *client.Client, sessionID string) client.PendingInteraction {
	t.Helper()
	var found client.PendingInteraction
	testutil.Spin(t, "pending approval of the session", func() bool {
		pending, err := c.ListPendingInteractions(ctx)
		if err != nil {
			return false
		}
		for i := range pending.Requests {
			if pending.Requests[i].SessionID == sessionID {
				found = pending.Requests[i]
				return true
			}
		}
		return false
	})
	return found
}

// answerUnlistedBridgeToolCard denies the card of the bridge tool that did not
// opt in to run without asking, and checks the denial reached the vendor.
func answerUnlistedBridgeToolCard(t *testing.T, ctx context.Context, c *client.Client, sessionID string) {
	t.Helper()
	card := awaitSessionCard(t, ctx, c, sessionID)
	if card.Summary != failureUXAskCancel {
		t.Fatalf("second card = %+v, want the not pre-approved %s", card, failureUXAskCancel)
	}
	answerAskCard(t, ctx, c, &card, failureUXAskDeny)
	awaitFailureUXText(t, ctx, c, sessionID, failureUXAssistant, failureUXAskAnswered+failureUXAskCancel+"="+failureUXAskDeny)
}
