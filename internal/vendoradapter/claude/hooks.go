package claude

// Hook runs (vendor-runtime §5.1.1): system/hook_started and
// system/hook_response with the same hook_id become one notice(hook) item that
// holds the hook's name, event, outcome, exit code and output. The output is
// vendor data: it only travels in the sealed item content, is cut and redacted
// by the transcript view like tool output, and is never logged.

import (
	"cmp"
	"encoding/json"
	"slices"

	"github.com/syurodev/fugue/internal/transcript"
)

const (
	levelError = "error"
)

type wireHook struct {
	HookID   string `json:"hook_id"`
	Name     string `json:"hook_name"`
	Event    string `json:"hook_event"`
	Output   string `json:"output"`
	Stdout   string `json:"stdout"`
	Stderr   string `json:"stderr"`
	ExitCode *int   `json:"exit_code"`
	Outcome  string `json:"outcome"`
}

// hookRun is a hook that started and has not answered yet.
type hookRun struct {
	name, event, rawRef, turn string
	// line orders unanswered hooks by when they started.
	line int
}

func (n *Normalizer) normalizeHookStarted(line []byte, env *envelope) Observation {
	var w wireHook
	if json.Unmarshal(line, &w) != nil || w.HookID == "" {
		return n.unsupported(env, "system/hook_started")
	}
	if n.hooks == nil {
		n.hooks = map[string]*hookRun{}
	}
	n.hooks[w.HookID] = &hookRun{name: w.Name, event: w.Event, rawRef: n.rawRef(env), turn: n.currentTurnID(), line: n.line}
	return Observation{}
}

func (n *Normalizer) normalizeHookResponse(line []byte, env *envelope) Observation {
	var w wireHook
	if json.Unmarshal(line, &w) != nil || w.HookID == "" {
		return n.unsupported(env, "system/hook_response")
	}
	run := n.hooks[w.HookID]
	delete(n.hooks, w.HookID)
	name, event, turn := w.Name, w.Event, n.currentTurnID()
	if run != nil {
		name, event = firstNonEmpty(name, run.name), firstNonEmpty(event, run.event)
		turn = firstNonEmpty(run.turn, turn)
	}
	item := hookItem(n.session, turn, n.rawRef(env), w.HookID, &transcript.NoticeContent{
		Text:     hookOutput(&w),
		Hook:     name,
		Event:    event,
		Outcome:  w.Outcome,
		ExitCode: w.ExitCode,
	})
	return n.deliverHook(&item)
}

// deliverHook emits a finished hook item on its turn, or holds it until the
// first turn exists: a startup hook runs before the first send.
func (n *Normalizer) deliverHook(item *transcript.Item) Observation {
	if item.TurnID == "" {
		n.pendingHooks = append(n.pendingHooks, *item)
		return Observation{}
	}
	return Observation{Records: []transcript.Item{*item}}
}

// attachPendingHooks gives the held startup hooks the turn that just began.
func (n *Normalizer) attachPendingHooks(obs *Observation) {
	turn := n.currentTurnID()
	if len(n.pendingHooks) == 0 || turn == "" {
		return
	}
	held := n.pendingHooks
	n.pendingHooks = nil
	for i := range held {
		held[i].TurnID = turn
	}
	obs.Records = append(held, obs.Records...)
}

// abandonedHooks turns every hook that started without an answer into an item
// with outcome "unknown": the process died or the turn ended before the hook
// reported, and the user still sees that it ran.
func (n *Normalizer) abandonedHooks() []transcript.Item {
	type open struct {
		id  string
		run *hookRun
	}
	runs := make([]open, 0, len(n.hooks))
	for id, run := range n.hooks {
		runs = append(runs, open{id, run})
	}
	slices.SortFunc(runs, func(a, b open) int { return cmp.Compare(a.run.line, b.run.line) })
	var out []transcript.Item
	for _, r := range runs {
		turn := firstNonEmpty(r.run.turn, n.currentTurnID())
		if turn == "" {
			continue
		}
		out = append(out, hookItem(n.session, turn, r.run.rawRef, r.id, &transcript.NoticeContent{
			Hook: r.run.name, Event: r.run.event, Outcome: transcript.HookOutcomeUnknown,
		}))
		delete(n.hooks, r.id)
	}
	return out
}

func hookItem(session, turn, rawRef, hookID string, content *transcript.NoticeContent) transcript.Item {
	return transcript.Item{
		ID:        "hook-" + hookID,
		SessionID: session,
		TurnID:    turn,
		Kind:      transcript.Notice,
		RawRef:    rawRef,
		Metadata:  transcript.NoticeMetadata{Level: hookLevel(content), Code: transcript.NoticeHook},
		Content:   *content,
	}
}

// hookLevel is error when the hook exited non-zero or reported a failed
// outcome, and info otherwise (an unfinished hook is not a known failure).
func hookLevel(c *transcript.NoticeContent) string {
	if c.ExitCode != nil && *c.ExitCode != 0 {
		return levelError
	}
	switch c.Outcome {
	case "error", "failed", "failure", "timeout":
		return levelError
	default:
		return noticeLevelInfo
	}
}

// hookOutput is what the hook printed: the combined output when the CLI gives
// it, else stdout then stderr.
func hookOutput(w *wireHook) string {
	if w.Output != "" {
		return w.Output
	}
	if w.Stdout != "" && w.Stderr != "" {
		return w.Stdout + "\n" + w.Stderr
	}
	return w.Stdout + w.Stderr
}

func firstNonEmpty(values ...string) string {
	for _, v := range values {
		if v != "" {
			return v
		}
	}
	return ""
}
