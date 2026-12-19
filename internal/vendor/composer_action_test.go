package vendor

import (
	"strings"
	"testing"
)

func TestDecideEnter(t *testing.T) {
	t.Parallel()
	const locked = "locked line"
	for _, tc := range []struct {
		name   string
		facts  ComposerFacts
		action EnterAction
		reason string // a substring, or "" for none
	}{
		{"ready sends", ComposerFacts{State: string(StateReady)}, EnterSend, ""},
		{"a running turn is steered when the vendor can", ComposerFacts{State: string(StateRunning), Steer: true}, EnterSteer, ""},
		{"a running turn queues when the vendor cannot steer", ComposerFacts{State: string(StateRunning)}, EnterQueue, ""},
		{"a full queue blocks", ComposerFacts{State: string(StateRunning), Queued: MaxQueuedPrompts}, EnterBlocked, "at most 10"},
		{"one below the limit still queues", ComposerFacts{State: string(StateRunning), Queued: MaxQueuedPrompts - 1}, EnterQueue, ""},
		{"an approval blocks a steering vendor", ComposerFacts{State: string(StateAwaitingApproval), Steer: true}, EnterBlocked, "approval"},
		{"an approval queues for a vendor that cannot steer", ComposerFacts{State: string(StateAwaitingApproval)}, EnterQueue, ""},
		{"a starting session blocks", ComposerFacts{State: string(StateStarting)}, EnterBlocked, "starting"},
		{"a locked vault blocks", ComposerFacts{State: string(StateWaiting), WaitingReason: "vault_locked"}, EnterBlocked, "vault"},
		{"a quota wait blocks", ComposerFacts{State: string(StateWaiting), WaitingReason: "quota"}, EnterBlocked, "quota"},
		{"an unknown state blocks", ComposerFacts{State: "mystery"}, EnterBlocked, "waiting"},
		{"a stopped session that resumes sends", ComposerFacts{State: "detached", Stopped: true, SendResumes: true}, EnterSend, ""},
		{"a stopped session that cannot resume says the locked line", ComposerFacts{State: "closed", Stopped: true, LockedText: locked}, EnterBlocked, locked},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := DecideEnter(&tc.facts)
			if got.Action != tc.action || (tc.reason == "") != (got.Reason == "") || !strings.Contains(got.Reason, tc.reason) {
				t.Fatalf("DecideEnter(%+v) = %+v, want %s %q", tc.facts, got, tc.action, tc.reason)
			}
		})
	}
}

func TestQueuePreview(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct {
		text        string
		attachments int
		want        string
	}{
		"whitespace collapses":        {"  hello \n\t world  ", 0, "hello world"},
		"one attachment, no text":     {"  ", 1, "[1 attachment]"},
		"many attachments":            {"", 3, "[3 attachments]"},
		"text wins over the count":    {"hi", 2, "hi"},
		"bidi and zero-width dropped": {"ab\u202ecd\u200bef\x07g", 0, "abcdefg"},
		"only invisible with files":   {"\u202e\u200b", 1, "[1 attachment]"},
		"long text is cut":            {strings.Repeat("é", 400), 0, strings.Repeat("é", queuePreviewRunes-1) + "…"},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			if got := QueuePreview(tc.text, tc.attachments); got != tc.want {
				t.Fatalf("QueuePreview = %q, want %q", got, tc.want)
			}
		})
	}
}
