package claude

import "testing"

const (
	unsolicitedAssistantUUID = "22222222-2222-4222-8222-222222222222"
	unsolicitedToolUse       = `{"type":"assistant","uuid":"` + unsolicitedAssistantUUID + `","message":{"id":"msg-bg","model":"m","role":"assistant","content":[{"type":"tool_use","id":"toolu-bg","name":"Bash","input":{"command":"true"}}]}}`
	unsolicitedToolResult    = `{"type":"user","uuid":"33333333-3333-4333-8333-333333333333","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu-bg","content":"ok"}]}}`
	unsolicitedResult        = `{"type":"result","subtype":"success","is_error":false,"uuid":"r","usage":{}}`
)

// Assistant output after a finished turn, with nothing sent, opens a vendor
// turn: the tool call, its later result and the usage item share it, and the
// result frame ends it.
func TestAssistantOutputAfterAFinishedTurnOpensAVendorTurn(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("fugue-turn")
	feed(t, n, unsolicitedResult)

	call := feed(t, n, unsolicitedToolUse)
	const want = "vendor-" + unsolicitedAssistantUUID
	if len(call.Records) != 1 || call.Records[0].TurnID != want {
		t.Fatalf("tool call records = %+v, want one item on turn %q", call.Records, want)
	}
	done := feed(t, n, unsolicitedToolResult)
	if len(done.Updates) != 1 || done.Updates[0].After.TurnID != want {
		t.Fatalf("tool result updates = %+v, want an update on turn %q", done.Updates, want)
	}
	end := feed(t, n, unsolicitedResult)
	if end.TurnEnd == nil || end.TurnEnd.TurnID != want || end.TurnEnd.Outcome != OutcomeCompleted {
		t.Fatalf("turn end = %+v, want completed on %q", end.TurnEnd, want)
	}
	next := feed(t, n, unsolicitedToolUse)
	if len(next.Records) != 1 || next.Records[0].TurnID != want {
		t.Fatalf("second unsolicited turn = %+v, want its own turn named after its frame", next.Records)
	}
}

// Before the host has sent anything, output with no turn is startup output and
// opens nothing.
func TestAssistantOutputBeforeTheFirstSendOpensNoTurn(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	obs := feed(t, n, unsolicitedToolUse)
	if len(obs.Records) != 1 || obs.Records[0].TurnID != "" {
		t.Fatalf("records = %+v, want one item with no turn", obs.Records)
	}
}
