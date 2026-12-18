package app

// The composer rules at the application layer (FUG-396): the probe cache on a
// fake clock, the stopped-session lock for a team lead and member, the seen
// command list, the principal check and the user input the Send path builds.

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	cmpPNG       = "image/png"
	cmpClosed    = "closed"
	cmpLead      = "lead"
	cmpRunning   = "running"
	cmpDefault   = "default"
	cmpPlan      = "plan"
	cmpPlanLabel = "Plan"
	cmpReady     = "ready"
	cmpNew       = "new"
	cmpInit      = "init"
)

func probeCacheService(clk clock.Clock, ad *listingAdapter) *VendorService {
	svc := listingService(clk, map[string]vendor.Adapter{VendorClaude: ad}, nil)
	svc.probes = newProbeCache(clk)
	return svc
}

func mustProbe(t *testing.T, call func() ([]VendorProbeView, error)) VendorProbeView {
	t.Helper()
	views, err := call()
	if err != nil || len(views) != 1 {
		t.Fatalf("probe = %v, %v", views, err)
	}
	return views[0]
}

func TestProbeAnswersFromTheCacheUntilItsTTL(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	ad := &listingAdapter{}
	svc := probeCacheService(clk, ad)
	probe := func() VendorProbeView {
		return mustProbe(t, func() ([]VendorProbeView, error) {
			return svc.Probe(t.Context(), testAppPrincipal, []string{VendorClaude})
		})
	}
	if first := probe(); first.Outcome != CheckOK || ad.probes.Load() != 1 {
		t.Fatalf("first probe = %+v after %d runs", first, ad.probes.Load())
	}
	probe()
	if got := ad.probes.Load(); got != 1 {
		t.Fatalf("a probe inside the TTL ran the CLI again: %d runs", got)
	}
	clk.Advance(VendorProbeTTL - time.Second)
	probe()
	if got := ad.probes.Load(); got != 1 {
		t.Fatalf("a probe just inside the TTL ran the CLI again: %d runs", got)
	}
	clk.Advance(time.Second)
	probe()
	if got := ad.probes.Load(); got != 2 {
		t.Fatalf("a probe past the TTL did not run again: %d runs", got)
	}
}

func TestProbeFreshBypassesTheCacheAndRefreshesIt(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	ad := &listingAdapter{}
	svc := probeCacheService(clk, ad)
	call := func(fresh bool) {
		t.Helper()
		mustProbe(t, func() ([]VendorProbeView, error) {
			if fresh {
				return svc.ProbeFresh(t.Context(), testAppPrincipal, []string{VendorClaude})
			}
			return svc.Probe(t.Context(), testAppPrincipal, []string{VendorClaude})
		})
	}
	call(false)
	call(true)
	if got := ad.probes.Load(); got != 2 {
		t.Fatalf("a fresh probe ran %d times in all, want 2", got)
	}
	call(false)
	if got := ad.probes.Load(); got != 2 {
		t.Fatalf("the fresh probe did not refresh the cache: %d runs", got)
	}
}

func TestAnAccountCheckRefreshesTheProbeCache(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(listingTestEpoch())
	ad := &listingAdapter{}
	svc := probeCacheService(clk, ad)
	svc.checkVendors(t.Context(), []string{VendorClaude})
	mustProbe(t, func() ([]VendorProbeView, error) {
		return svc.Probe(t.Context(), testAppPrincipal, []string{VendorClaude})
	})
	if got := ad.probes.Load(); got != 1 {
		t.Fatalf("a user-initiated check always runs and then feeds the cache: %d runs", got)
	}
}

func TestAMissingCLIOrAFailedCheckInvalidatesTheCache(t *testing.T) {
	t.Parallel()
	for name, failure := range map[string]error{
		"cli missing":  errcode.New(errcode.NotFound, "no cli"),
		"check failed": errcode.New(errcode.Internal, "boom"),
	} {
		clk := clock.NewFake(listingTestEpoch())
		ad := &listingAdapter{}
		svc := probeCacheService(clk, ad)
		mustProbe(t, func() ([]VendorProbeView, error) {
			return svc.Probe(t.Context(), testAppPrincipal, []string{VendorClaude})
		})
		ad.probeErr = failure
		svc.checkVendors(t.Context(), []string{VendorClaude})
		ad.probeErr = nil
		runs := ad.probes.Load()
		mustProbe(t, func() ([]VendorProbeView, error) {
			return svc.Probe(t.Context(), testAppPrincipal, []string{VendorClaude})
		})
		if got := ad.probes.Load(); got != runs+1 {
			t.Errorf("%s: the cache survived the failure (%d runs, want %d)", name, got, runs+1)
		}
	}
}

func TestCheckAttachmentsSaysTryAgainWhenTheVendorCannotBeProbed(t *testing.T) {
	t.Parallel()
	ad := &listingAdapter{probeErr: errcode.New(errcode.Internal, "boom")}
	svc := probeCacheService(clock.NewFake(listingTestEpoch()), ad)
	verdicts, err := svc.CheckAttachments(t.Context(), testAppPrincipal, VendorClaude, []vendor.AttachmentCandidate{{Name: "a.png", MediaType: cmpPNG, Size: 3}})
	if err != nil || len(verdicts) != 1 || verdicts[0].Err != vendor.AttachmentUnavailable {
		t.Fatalf("verdicts = %+v, err %v", verdicts, err)
	}
}

func stoppedView(over func(*VendorSessionView)) *VendorSessionView {
	v := &VendorSessionView{ID: "s1", Vendor: VendorClaude, State: cmpClosed, CloseReason: "user_request", Resumable: true}
	if over != nil {
		over(v)
	}
	return v
}

func TestComposerStateLocksAStoppedSessionSendCannotResume(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name       string
		view       *VendorSessionView
		wantResume bool
		wantLocked bool
	}{
		{"a resumable lone session", stoppedView(nil), true, false},
		{"a team lead", stoppedView(func(v *VendorSessionView) { v.TeamID, v.LeadSessionID = "t1", "s1" }), true, false},
		{"a team member with resumable true and no block", stoppedView(func(v *VendorSessionView) { v.TeamID, v.LeadSessionID = "t1", cmpLead }), false, true},
		{"a blocked session", stoppedView(func(v *VendorSessionView) { v.Resumable, v.ResumeBlock = false, "no_handle" }), false, true},
		{"a running session", stoppedView(func(v *VendorSessionView) { v.State = cmpRunning }), false, false},
	}
	for _, tc := range cases {
		got := composerStateOf(tc.view, nil, vendor.ModeCapability{})
		if got.SendResumes != tc.wantResume || (got.LockedText != "") != tc.wantLocked {
			t.Errorf("%s: send_resumes %v, locked %q; want %v and locked %v", tc.name, got.SendResumes, got.LockedText, tc.wantResume, tc.wantLocked)
		}
	}
	member := composerStateOf(cases[2].view, nil, vendor.ModeCapability{})
	if member.LockedText != vendor.LockedText("") {
		t.Errorf("a member with no block reads the default lock text, got %q", member.LockedText)
	}
}

func TestComposerStateCarriesTheSessionsPermissionChip(t *testing.T) {
	t.Parallel()
	modes := vendor.ModeCapability{Info: []vendor.ModeInfo{{ID: cmpDefault, Label: "Ask"}, {ID: cmpPlan, Label: cmpPlanLabel}}}
	v := stoppedView(func(v *VendorSessionView) {
		v.State, v.PermissionMode, v.AvailablePermissionModes = cmpReady, cmpPlan, []string{cmpPlan}
	})
	got := composerStateOf(v, nil, modes)
	if len(got.PermissionOptions) != 1 || got.PermissionOptions[0].ID != cmpPlan || got.PermissionChip.Label != cmpPlanLabel || !got.PermissionChip.ReadOnly {
		t.Fatalf("state = %+v", got)
	}
}

func TestSeenCommandsEvictTheLeastRecentlyUsed(t *testing.T) {
	t.Parallel()
	var c seenCommands
	list := []vendor.SlashCommand{{Name: "compact"}}
	for i := range seenCommandLimit {
		c.put(fmt.Sprint("k", i), list)
	}
	if _, _, ok := c.get("k0"); !ok {
		t.Fatal("k0 must still be there")
	}
	c.put(cmpNew, list)
	if _, _, ok := c.get("k1"); ok {
		t.Error("k1 was the least recently used and must be evicted")
	}
	for _, key := range []string{"k0", cmpNew, "k2"} {
		if _, _, ok := c.get(key); !ok {
			t.Errorf("%s must survive", key)
		}
	}
	if len(c.entries) != seenCommandLimit {
		t.Errorf("entries = %d, want %d", len(c.entries), seenCommandLimit)
	}
}

func TestSeenCommandsRevisionOnlyRises(t *testing.T) {
	t.Parallel()
	var c seenCommands
	a := c.put("a", nil)
	b := c.put("b", nil)
	again := c.put("a", []vendor.SlashCommand{{Name: cmpInit}})
	if a >= b || b >= again {
		t.Fatalf("revisions %d, %d, %d must rise", a, b, again)
	}
	list, revision, ok := c.get("a")
	if !ok || revision != again || len(list) != 1 || list[0].Name != cmpInit {
		t.Fatalf("get = %v, %d, %v", list, revision, ok)
	}
}

func TestComposerReadsRefuseANonLocalPrincipal(t *testing.T) {
	t.Parallel()
	svc := &VendorService{}
	const stranger = "session"
	_, err := svc.DraftComposer(t.Context(), stranger, &DraftComposerQuery{})
	requireCode(t, err, errcode.PermissionDenied)
	_, err = svc.CommandMenu(t.Context(), stranger, &CommandMenuQuery{})
	requireCode(t, err, errcode.PermissionDenied)
	_, err = svc.ComposerState(t.Context(), stranger, "s1", nil)
	requireCode(t, err, errcode.PermissionDenied)
	_, err = svc.CheckAttachments(t.Context(), stranger, VendorClaude, nil)
	requireCode(t, err, errcode.PermissionDenied)
}

func TestDraftComposerWithNoWorkspaceBlocksNothing(t *testing.T) {
	t.Parallel()
	roots, known, err := (&VendorService{}).usableRoots(t.Context(), "")
	if err != nil || known || len(roots) != 0 {
		t.Fatalf("usableRoots(\"\") = %v, %v, %v", roots, known, err)
	}
	if blocked, hint := vendor.DraftSendGuard(known, roots, ""); blocked || hint != "" {
		t.Fatalf("an unknown workspace must block nothing, got %v %q", blocked, hint)
	}
}

func TestSendInlinesAttachmentsUnderTheHostSanitisedName(t *testing.T) {
	t.Parallel()
	in, err := userInput(&VendorInput{Text: "look", Attachments: []VendorAttachment{{Name: "..\\x\\evil\u202egnp.exe", MediaType: "text/plain", Data: []byte("hi")}}})
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(in.Text, "--- attachment: evilgnp.exe (") || strings.ContainsRune(in.Text, 0x202e) {
		t.Fatalf("prompt text = %q", in.Text)
	}
	_, err = userInput(&VendorInput{Attachments: []VendorAttachment{{Name: "n.txt", MediaType: "text/plain", Data: []byte("a\x00b")}}})
	requireCode(t, err, errcode.InvalidArgument)
}
