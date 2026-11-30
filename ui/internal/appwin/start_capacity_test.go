package appwin

import (
	"errors"
	"fmt"
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"

	"github.com/syurodev/fugue/ui/internal/session"
)

const (
	testStartModel  = "opus"
	testStartEffort = "high"
)

var errCapacityText = errors.New("the host already runs the maximum number of vendor sessions")

// capacityRefusal is the error the poster hands back for a start the host
// refused with vendor.capacity: a connect error whose typed detail carries the
// counts, wrapped the way the client wraps a failed call.
func capacityRefusal(t *testing.T, detail *hostv1.ErrorDetail) error {
	t.Helper()
	d, err := connect.NewErrorDetail(detail)
	if err != nil {
		t.Fatal(err)
	}
	cerr := connect.NewError(connect.CodeResourceExhausted, errCapacityText)
	cerr.AddDetail(d)
	return fmt.Errorf("start the session: %w", cerr)
}

// TestCapacityMessageNamesWhatIsFullAndWhatHelps pins the wording for each
// scope, and the fallback for a host that sent no counts.
func TestCapacityMessageNamesWhatIsFullAndWhatHelps(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name string
		in   client.Capacity
		want string
	}{
		{
			"machine",
			client.Capacity{Running: 8, Limit: 8, Scope: client.CapacityScopeMachine},
			"8 of 8 vendor sessions are running. Close a session, or raise max_sessions in the host config.",
		},
		{
			"account",
			client.Capacity{Running: 4, Limit: 4, Scope: client.CapacityScopeAccount},
			"4 of 4 sessions are running on this vendor account. Close a session, or raise per_account_sessions in the host config.",
		},
		{
			"no counts",
			client.Capacity{},
			"The host is at its vendor session limit. Close a session, or raise max_sessions in the host config.",
		},
	}
	for _, tc := range tests {
		if got := capacityMessage(tc.in); got != tc.want {
			t.Errorf("%s: message = %q, want %q", tc.name, got, tc.want)
		}
	}
}

func startRefusedScreens(t *testing.T, model string) *screens {
	t.Helper()
	sc := buildShotScreens(t, "")
	sc.openDraft("w1")
	d := sc.composer.draft
	d.model = model
	d.modelField.SetText(model)
	d.effort = testStartEffort
	d.area.SetText("Explain the failure")
	d.trackStart("cap-start", &pendingDraftStart{draftGen: d.gen, prompt: "Explain the failure", model: model, effort: testStartEffort})
	sc.applyPostResult(session.PostResult{
		Kind:      session.PostStart,
		CommandID: "cap-start",
		Err: capacityRefusal(t, &hostv1.ErrorDetail{
			Code: "vendor.capacity", RunningSessions: 8, SessionLimit: 8, SessionLimitScope: "machine",
		}),
	})
	return sc
}

// TestStartRefusedOverCapacityShowsTheMessageAndKeepsTheForm pins the FUG-55
// refusal on the draft chat: the draft stays active with text, workspace and
// profile intact, the starting mark clears so the user can retry, and the
// error line carries the host's counts.
func TestStartRefusedOverCapacityShowsTheMessageAndKeepsTheForm(t *testing.T) {
	t.Parallel()
	sc := startRefusedScreens(t, testStartModel)
	d := sc.composer.draft
	want := "8 of 8 vendor sessions are running. Close a session, or raise max_sessions in the host config."
	if d.lastErr != want || !d.refused {
		t.Fatalf("refusal line = %q (refused %v), want %q", d.lastErr, d.refused, want)
	}
	if d.starting {
		t.Fatal("the starting mark survived the refusal")
	}
	if !d.active || d.wsID != "w1" || d.model != testStartModel || d.effort != testStartEffort || d.area.Text() != "Explain the failure" {
		t.Fatalf("the draft was lost: active %v, workspace %q, model %q, effort %q, text %q", d.active, d.wsID, d.model, d.effort, d.area.Text())
	}
	if sc.open != "" {
		t.Fatalf("a refused start opened session %q", sc.open)
	}
	// A retried start that fails replaces the line and drops the warning tone.
	d.trackStart("cap-retry", &pendingDraftStart{draftGen: d.gen, prompt: d.area.Text()})
	sc.applyPostResult(session.PostResult{Kind: session.PostStart, CommandID: "cap-retry", Err: errCapacityText})
	if d.refused || strings.Contains(d.lastErr, "Close a session") {
		t.Fatalf("a plain failure kept the refusal: %q (refused %v)", d.lastErr, d.refused)
	}
}
