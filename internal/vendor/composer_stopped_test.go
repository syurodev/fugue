package vendor

import (
	"slices"
	"strings"
	"testing"
)

// Ported from desktop/src/renderer/modules/session/stoppedSession.test.ts,
// data/contextRefresh.test.ts and data/multiAgentCommand.test.ts.

const (
	textClosed    = "This session is closed."
	textStartNew  = "Start a new session."
	reasonTurnEnd = "turn-end"
)

func TestLockedTextIsTheDefaultForAnEmptyBlock(t *testing.T) {
	t.Parallel()
	if got := LockedText(""); got != "This session cannot continue. Start a new session above." {
		t.Fatalf("LockedText(\"\") = %q", got)
	}
}

func intp(n int) *int { return &n }

func TestStoppedNoticeCloseReasons(t *testing.T) {
	t.Parallel()
	cases := map[string]string{
		string(CloseUserRequest):      "You closed this session.",
		string(CloseVendorExit):       "The vendor process exited on its own.",
		string(CloseHostStop):         "The Fugue host stopped this session.",
		string(CloseActorFailure):     "The session stopped after an internal error.",
		"":                            textClosed,
		"something-a-newer-host-says": textClosed,
		"<script>alert(1)</script>":   textClosed,
	}
	for closeReason, reason := range cases {
		n := NewStoppedNotice(&StoppedSession{State: string(StateClosed), CloseReason: closeReason, Resumable: true})
		if n.Title != "Session closed" || n.Reason != reason {
			t.Errorf("close_reason %q: title %q reason %q, want %q", closeReason, n.Title, n.Reason, reason)
		}
	}
}

func TestStoppedNoticeDetachedAndNext(t *testing.T) {
	t.Parallel()
	n := NewStoppedNotice(&StoppedSession{State: string(StateDetached), Resumable: true})
	if n.Title != "Session detached" || n.Reason != "The host restarted while this session ran." {
		t.Fatalf("detached notice = %+v", n)
	}
	resumable := NewStoppedNotice(&StoppedSession{State: string(StateClosed), CloseReason: string(CloseUserRequest), Resumable: true})
	for _, want := range []string{"Send or Resume continues the same conversation", "No earlier turn runs again"} {
		if !strings.Contains(resumable.Next, want) {
			t.Errorf("resumable next %q lacks %q", resumable.Next, want)
		}
	}
	blocked := []struct{ block, said, todo, locked string }{
		{"no_handle", "has not reported a session id", textStartNew, "the vendor reported no session id"},
		{"vendor_cannot", "This vendor cannot resume a session", textStartNew, "this vendor cannot resume"},
		{"stop_unproved", "previous process may still be running", "Restart the Fugue host, then Resume.", "Restart the Fugue host, then resume"},
		{"", "This session cannot be resumed", textStartNew, "Start a new session above"},
		{"a-newer-host-code", "This session cannot be resumed", textStartNew, "Start a new session above"},
	}
	for _, tc := range blocked {
		n := NewStoppedNotice(&StoppedSession{State: string(StateClosed), CloseReason: string(CloseHostStop), ResumeBlock: tc.block})
		if !strings.Contains(n.Next, tc.said) || !strings.Contains(n.Next, tc.todo) || !strings.Contains(LockedText(tc.block), tc.locked) {
			t.Errorf("resume_block %q: next %q, locked %q", tc.block, n.Next, LockedText(tc.block))
		}
	}
}

func TestStopNeedsBannerTable(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name string
		s    StoppedSession
		want bool
	}{
		{"host_stop with no turn in flight is quiet", StoppedSession{CloseReason: string(CloseHostStop)}, false},
		{"user_request is quiet", StoppedSession{CloseReason: string(CloseUserRequest)}, false},
		{"vendor_exit with code 0 is quiet", StoppedSession{CloseReason: string(CloseVendorExit), ExitCode: intp(0)}, false},
		{"vendor_exit with a non-zero code shows", StoppedSession{CloseReason: string(CloseVendorExit), ExitCode: intp(1)}, true},
		{"vendor_exit with no readable code shows", StoppedSession{CloseReason: string(CloseVendorExit)}, true},
		{"actor_failure shows", StoppedSession{CloseReason: string(CloseActorFailure)}, true},
		{"a detached session shows", StoppedSession{State: string(StateDetached)}, true},
		{"a host_stop that left a turn unknown shows", StoppedSession{CloseReason: string(CloseHostStop), LastTurnUnknown: true}, true},
		{"a user_request that left a turn unknown shows", StoppedSession{CloseReason: string(CloseUserRequest), LastTurnUnknown: true}, true},
		{"a clean vendor_exit that left a turn unknown shows", StoppedSession{CloseReason: string(CloseVendorExit), ExitCode: intp(0), LastTurnUnknown: true}, true},
		{"no_handle shows", StoppedSession{CloseReason: string(CloseHostStop), ResumeBlock: "no_handle"}, true},
		{"vendor_cannot shows", StoppedSession{CloseReason: string(CloseUserRequest), ResumeBlock: "vendor_cannot"}, true},
		{"stop_unproved shows", StoppedSession{CloseReason: string(CloseHostStop), ResumeBlock: "stop_unproved"}, true},
		{"an empty close reason shows", StoppedSession{}, true},
		{"a reason a newer host sends shows", StoppedSession{CloseReason: "something-new"}, true},
	}
	for _, tc := range cases {
		s := tc.s
		if s.State == "" {
			s.State = string(StateClosed)
		}
		s.Resumable = s.ResumeBlock == ""
		if got := NewStoppedNotice(&s).NeedsBanner; got != tc.want {
			t.Errorf("%s: NeedsBanner = %v, want %v", tc.name, got, tc.want)
		}
	}
}

func TestStoppedNoticeNamesExitCodeAndUnfinishedTurn(t *testing.T) {
	t.Parallel()
	n := NewStoppedNotice(&StoppedSession{State: string(StateClosed), CloseReason: string(CloseVendorExit), Resumable: true, ExitCode: intp(1), DisplayName: "Claude", LastTurnUnknown: true})
	if want := "Claude exited (code 1). The last turn may not have finished."; n.Reason != want {
		t.Fatalf("reason = %q, want %q", n.Reason, want)
	}
	n = NewStoppedNotice(&StoppedSession{State: string(StateClosed), CloseReason: string(CloseVendorExit), Resumable: true, ExitCode: intp(2)})
	if want := "The vendor exited (code 2)."; n.Reason != want {
		t.Fatalf("reason = %q, want %q", n.Reason, want)
	}
}

func TestIsStoppedState(t *testing.T) {
	t.Parallel()
	for _, s := range []string{string(StateDetached), string(StateClosed)} {
		if !IsStoppedState(s) {
			t.Errorf("%q must be stopped", s)
		}
	}
	for _, s := range []string{"starting", "ready", "running", "awaiting_approval", "waiting", ""} {
		if IsStoppedState(s) {
			t.Errorf("%q must not be stopped", s)
		}
	}
}

func TestSendResumes(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name                string
		resumable           bool
		teamID, leadSession string
		want                bool
	}{
		{"a resumable lone session", true, "", "", true},
		{"a team lead", true, "t1", "s1", true},
		{"a blocked session", false, "", "", false},
		{"a team member keeps following orchestration", true, "t1", "lead", false},
	}
	for _, tc := range cases {
		if got := SendResumes(tc.resumable, "s1", tc.teamID, tc.leadSession); got != tc.want {
			t.Errorf("%s: SendResumes = %v, want %v", tc.name, got, tc.want)
		}
	}
}

// contextReasonFor applies the policy the way a client does, to check that the
// hint carries enough to decide every case of the former TypeScript table.
func contextReasonFor(p *ContextRefreshPolicy, prev *contextSignals, next contextSignals) string {
	switch {
	case prev == nil:
		// The first signals never refresh: the usage is read on mount.
		return ""
	case turnEnded(p, prev.state, next.state):
		return reasonTurnEnd
	case p.has(RefreshOnCompaction) && next.compactions > prev.compactions:
		return "compaction"
	case modelSwitched(p, prev.model, next.model):
		return "model"
	}
	return ""
}

func (p *ContextRefreshPolicy) has(e ContextRefreshEvent) bool { return slices.Contains(p.Events, e) }

func turnEnded(p *ContextRefreshPolicy, prev, next string) bool {
	return p.has(RefreshOnTurnEnd) && slices.Contains(p.TurnStates, prev) && !slices.Contains(p.TurnStates, next) && next != ""
}

func modelSwitched(p *ContextRefreshPolicy, prev, next string) bool {
	return p.has(RefreshOnModelChange) && next != prev && prev != "" && next != ""
}

type contextSignals struct {
	state, model string
	compactions  int
}

func TestContextRefreshPolicy(t *testing.T) {
	t.Parallel()
	p := DefaultContextRefreshPolicy()
	sig := func(over func(*contextSignals)) contextSignals {
		s := contextSignals{state: "ready", model: "claude-sonnet-4-6"}
		if over != nil {
			over(&s)
		}
		return s
	}
	state := func(v string) contextSignals { return sig(func(s *contextSignals) { s.state = v }) }
	pv := func(s contextSignals) *contextSignals { return &s }
	cases := []struct {
		name string
		prev *contextSignals
		next contextSignals
		want string
	}{
		{"a turn ends from running", pv(state("running")), state("ready"), reasonTurnEnd},
		{"a turn ends from awaiting approval", pv(state("awaiting_approval")), state("ready"), reasonTurnEnd},
		{"never while a turn runs", pv(state("running")), state("running"), ""},
		{"never between running and awaiting approval", pv(state("running")), state("awaiting_approval"), ""},
		{"never when a turn starts", pv(state("ready")), state("running"), ""},
		{"the first signals never refresh", nil, state("ready"), ""},
		{"an unknown state never refreshes", pv(state("running")), state(""), ""},
		{"a compaction refreshes", pv(sig(nil)), sig(func(s *contextSignals) { s.compactions = 1 }), "compaction"},
		{"a model switch refreshes", pv(sig(nil)), sig(func(s *contextSignals) { s.model = "claude-opus-4-7" }), "model"},
		{"a model learned for the first time does not", pv(sig(func(s *contextSignals) { s.model = "" })), sig(func(s *contextSignals) { s.model = "claude-opus-4-7" }), ""},
	}
	for _, tc := range cases {
		if got := contextReasonFor(&p, tc.prev, tc.next); got != tc.want {
			t.Errorf("%s: reason = %q, want %q", tc.name, got, tc.want)
		}
	}
	if !slices.Equal(p.TurnStates, []string{"running", "awaiting_approval"}) || len(p.Events) != 3 {
		t.Errorf("policy = %+v, want the two turn states and the three events", p)
	}
}

func TestMultiAgentCommands(t *testing.T) {
	t.Parallel()
	got := MultiAgentCommands(vendorAgy)
	if len(got) != 3 || got[0] != "swarm" || got[1] != "teamwork" || got[2] != "run-workflow" {
		t.Fatalf("agy commands = %v", got)
	}
	for _, v := range []string{vendorClaude, vendorCodex, "", "AGY", "agy "} {
		if got := MultiAgentCommands(v); got != nil {
			t.Errorf("vendor %q commands = %v, want none", v, got)
		}
	}
}
