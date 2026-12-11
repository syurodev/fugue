package claude

// FUG-255: the normalizer forgets items no later frame can name, and a late
// frame for a forgotten id degrades without a notice, a panic or a lost session.

import (
	"fmt"
	"strconv"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
)

func nestedLine(parent, blocks string) string {
	return `{"type":"assistant","uuid":"u-n","parent_tool_use_id":"` + parent + `","session_id":"s","message":{"id":"m-n","content":[` + blocks + `]}}`
}

func nestedToolUse(parent, id, name string) string {
	return nestedLine(parent, `{"type":"tool_use","id":"`+id+`","name":"`+name+`","input":{}}`)
}

func nestedResult(parent, id string) string {
	return `{"type":"user","uuid":"u-nr","parent_tool_use_id":"` + parent + `","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"` + id + `","content":"ok","is_error":false}]}}`
}

func taskNotification(id string) string {
	return `{"type":"system","subtype":"task_notification","task_id":"task-` + id + `","tool_use_id":"` + id + `","status":"completed","summary":"done","usage":{"tool_uses":1,"duration_ms":1000}}`
}

func noNotice(t *testing.T, obs *Observation) {
	t.Helper()
	for i := range obs.Records {
		if obs.Records[i].Kind == transcript.Notice {
			t.Fatalf("unexpected notice: %+v", obs.Records[i])
		}
	}
}

// driveTurn runs one turn: a plan, many tool calls (every tenth unanswered)
// and, on even turns, a subagent with nested calls; every other subagent
// answers, the rest stay open until the turn end settles them.
func driveTurn(t *testing.T, n *Normalizer, turn, tools int) {
	t.Helper()
	n.BeginTurn("turn-" + strconv.Itoa(turn))
	feedLine(t, n, toolUseLine(fmt.Sprintf("plan-%d", turn), "TodoWrite", `{"todos":[{"content":"a","status":"in_progress","activeForm":"a"}]}`))
	for i := range tools {
		id := fmt.Sprintf("tool-%d-%d", turn, i)
		feedLine(t, n, toolUseLine(id, "Bash", `{"command":"x"}`))
		if i%10 != 0 {
			feedLine(t, n, toolResultLine(id, `"ok"`, false))
		}
	}
	if turn%2 != 0 {
		return
	}
	id := fmt.Sprintf("agent-%d", turn)
	feedLine(t, n, toolUseLine(id, "Agent", `{"description":"d"}`))
	for i := range 5 {
		child := fmt.Sprintf("%s-c%d", id, i)
		feedLine(t, n, nestedToolUse(id, child, "Read"))
		if i < 3 {
			feedLine(t, n, nestedResult(id, child))
		}
	}
	if turn%4 == 0 {
		feedLine(t, n, toolResultLine(id, `"done"`, false))
	}
}

func TestLongSessionKeepsTrackedMapsBounded(t *testing.T) {
	t.Parallel()
	const turns, toolsPerTurn = 100, 100 // 10,000 tool calls and 50 subagents
	n := NewNormalizer("s")
	maxItems := 0
	for turn := range turns {
		driveTurn(t, n, turn, toolsPerTurn)
		items, _, _, _, _ := n.trackedCounts()
		maxItems = max(maxItems, items)
		feedLine(t, n, unsolicitedResult)
		items, runs, links, events, texts := n.trackedCounts()
		if items > 1 || runs != 0 || links != 0 || events != 0 || texts > maxMsgCounts {
			t.Fatalf("turn %d: items=%d runs=%d links=%d events=%d texts=%d, want only the plan left and capped text counters", turn, items, runs, links, events, texts)
		}
	}
	if maxItems > toolsPerTurn+20 {
		t.Fatalf("maxItems = %d, want bounded by one turn", maxItems)
	}
	if len(n.released.set) > maxReleasedIDs || len(n.released.order) > maxReleasedIDs {
		t.Fatalf("tombstones = %d, cap %d", len(n.released.set), maxReleasedIDs)
	}
}

func TestToolResultFindsItsUseThenReleasesIt(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("a", "Bash", `{}`))
	feedLine(t, n, toolUseLine("b", "Bash", `{}`))
	obs := feed(t, n, toolResultLine("a", `"out"`, false))
	if len(obs.Updates) != 1 || obs.Updates[0].After.ID != "a" {
		t.Fatalf("updates = %+v", obs.Updates)
	}
	if items, _, _, _, _ := n.trackedCounts(); items != 1 {
		t.Fatalf("items = %d, want only the unanswered call", items)
	}
	if obs := feed(t, n, toolResultLine("b", `"out"`, false)); len(obs.Updates) != 1 {
		t.Fatalf("b was not found")
	}
}

func TestNestedCallsCorrelateAndAreReleasedWithTheirSubagent(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("p", "Agent", `{"description":"d"}`))
	feedLine(t, n, nestedToolUse("p", "inner-agent", "Agent"))
	feedLine(t, n, nestedToolUse("inner-agent", "deep", "Read"))
	obs := feed(t, n, nestedResult("inner-agent", "deep"))
	if len(obs.Updates) != 1 || obs.Subagent == nil || obs.Subagent.ParentItemID != "p" {
		t.Fatalf("deep result obs = %+v", obs)
	}
	feedLine(t, n, nestedToolUse("p", "pending-child", "Read"))
	if items, runs, links, _, _ := n.trackedCounts(); items != 3 || runs != 1 || links != 1 {
		t.Fatalf("items=%d runs=%d links=%d", items, runs, links)
	}
	end := feed(t, n, toolResultLine("p", `"final"`, false))
	if len(end.Updates) != 1 {
		t.Fatalf("subagent result updates = %d", len(end.Updates))
	}
	if items, runs, links, events, _ := n.trackedCounts(); items+runs+links+events != 0 {
		t.Fatalf("items=%d runs=%d links=%d events=%d, want all released", items, runs, links, events)
	}
}

func TestBackgroundSubagentSurvivesTurnEndAndIsReleasedOnNotification(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("bg", "Agent", `{"description":"d","run_in_background":true}`))
	feedLine(t, n, toolUseLine("plain", "Bash", `{}`))
	feedLine(t, n, nestedToolUse("bg", "child", "Read"))
	feedLine(t, n, `{"type":"system","subtype":"task_started","task_id":"task-bg","tool_use_id":"bg","is_backgrounded":true}`)
	feedLine(t, n, unsolicitedResult)
	if items, runs, _, _, _ := n.trackedCounts(); items != 2 || runs != 1 {
		t.Fatalf("after turn end items=%d runs=%d, want the subagent and its child", items, runs)
	}
	late := feed(t, n, nestedResult("bg", "child"))
	if len(late.Updates) != 1 {
		t.Fatalf("late child result updates = %d, want 1", len(late.Updates))
	}
	feedLine(t, n, nestedToolUse("bg", "child2", "Read"))
	done := feed(t, n, taskNotification("bg"))
	noNotice(t, &done)
	if len(done.Updates) != 1 || subagentMeta(t, &done.Updates[0].After).Status != toolSucceeded {
		t.Fatalf("notification updates = %+v", done.Updates)
	}
	if items, runs, links, events, _ := n.trackedCounts(); items+runs+links+events != 0 {
		t.Fatalf("items=%d runs=%d links=%d events=%d, want all released", items, runs, links, events)
	}
	// The result that wraps the same report may still arrive.
	wrap := feed(t, n, toolResultLine("bg", `"report"`, false))
	noNotice(t, &wrap)
}

func TestLateFramesForReleasedIDsDegradeWithoutNotices(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("a", "Bash", `{}`))
	feedLine(t, n, toolResultLine("a", `"x"`, false))
	feedLine(t, n, toolUseLine("p", "Agent", `{"description":"d"}`))
	feedLine(t, n, toolResultLine("p", `"x"`, false))
	for name, line := range map[string]string{
		"duplicate result":  toolResultLine("a", `"x"`, false),
		"denial":            `{"type":"system","subtype":"permission_denied","tool_name":"Bash","tool_use_id":"a","message":"no","uuid":"u-d","session_id":"s"}`,
		"subagent result":   toolResultLine("p", `"x"`, false),
		"task frame":        taskNotification("p"),
		"nested tool use":   nestedToolUse("p", "orphan", "Read"),
		"nested tool reply": nestedResult("p", "orphan"),
	} {
		obs := feed(t, n, line)
		noNotice(t, &obs)
		if len(obs.Updates) != 0 {
			t.Fatalf("%s: updates = %+v", name, obs.Updates)
		}
	}
	if items, runs, links, _, _ := n.trackedCounts(); items+runs+links != 0 {
		t.Fatalf("late frames re-created state: items=%d runs=%d links=%d", items, runs, links)
	}
}

func TestIDEvictedFromTheRingBecomesTheUsualNotice(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("first", "Bash", `{}`))
	feedLine(t, n, toolResultLine("first", `"x"`, false))
	for i := range maxReleasedIDs {
		id := "f" + strconv.Itoa(i)
		feedLine(t, n, toolUseLine(id, "Bash", `{}`))
		feedLine(t, n, toolResultLine(id, `"x"`, false))
	}
	obs := feed(t, n, toolResultLine("first", `"x"`, false))
	if len(obs.Records) != 1 || obs.Records[0].Kind != transcript.Notice {
		t.Fatalf("records = %+v, want the unsupported notice", obs.Records)
	}
}

func TestPlanStaysTrackedAcrossTurnEndUntilTheNextPlan(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("w1", "TodoWrite", `{"todos":[{"content":"a","status":"pending","activeForm":"a"}]}`))
	feedLine(t, n, unsolicitedResult)
	n.BeginTurn("t2")
	feedLine(t, n, toolUseLine("w2", "TodoWrite", `{"todos":[{"content":"a","status":"pending","activeForm":"a"}]}`))
	if items, _, _, _, _ := n.trackedCounts(); items != 1 {
		t.Fatalf("items = %d, want the newest plan only", items)
	}
}

func BenchmarkLongSessionTrackedState(b *testing.B) {
	b.ReportAllocs()
	n := NewNormalizer("s")
	n.BeginTurn("t")
	for i := range b.N {
		id := "tool-" + strconv.Itoa(i)
		if _, err := n.Normalize([]byte(toolUseLine(id, "Bash", `{}`))); err != nil {
			b.Fatal(err)
		}
		if _, err := n.Normalize([]byte(toolResultLine(id, `"ok"`, false))); err != nil {
			b.Fatal(err)
		}
	}
	items, _, _, _, _ := n.trackedCounts()
	b.ReportMetric(float64(items), "tracked_items")
}

// A vendor that reuses a message id in a later turn must not mint the same
// text item id twice: the store rejects a duplicate id (FUG-255 regression).
func TestReusedMessageIDAcrossTurnsKeepsTextItemIDsUnique(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	text := assistantLine(`{"type":"text","text":"hi"}`)
	seen := map[string]bool{}
	for turn := range 3 {
		n.BeginTurn("turn-" + strconv.Itoa(turn))
		item := oneRecord(t, feedRef(t, n, text))
		if seen[item.ID] {
			t.Fatalf("turn %d reused text item id %q", turn, item.ID)
		}
		seen[item.ID] = true
		feedLine(t, n, unsolicitedResult)
	}
}

func TestTextCountersAreCapped(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t")
	for i := range maxMsgCounts + 50 {
		n.countText("m" + strconv.Itoa(i))
	}
	if _, _, _, _, texts := n.trackedCounts(); texts != maxMsgCounts || len(n.msgOrder) != maxMsgCounts {
		t.Fatalf("texts = %d, order = %d, want %d", texts, len(n.msgOrder), maxMsgCounts)
	}
}
