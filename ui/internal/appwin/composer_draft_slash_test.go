package appwin

import (
	"image"
	"testing"

	"gioui.org/io/key"
	"gioui.org/layout"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
)

const (
	cmdReview     = "/review"
	cmdFugueState = "/fugue:status"
)

// slashTestCommands is the command list a session read returns in the draft
// tests and shots: two vendor commands (three in the shot) and one `/fugue:`
// command.
func slashTestCommands(revision uint64) client.Commands {
	const vendorGroup, fugueGroup = "vendor", "fugue"
	return client.Commands{
		Revision: revision,
		Groups: []client.CommandGroup{
			{Name: vendorGroup, Vendor: []string{"review", "security-review", "pr-comments"}},
			{Name: fugueGroup, Fugue: []client.FugueCommand{{Name: cmdFugueState, Owner: fugueGroup, Available: true}}},
		},
	}
}

// seedLastSessionCommands makes the fixture's s1 a Claude session in the
// backend workspace's web root and lands a command read for it.
func seedLastSessionCommands(fx *composerFixture) {
	fx.sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{{
		ID: "s1", Vendor: client.VendorClaude, State: stateReady, WorkspaceID: testWorkspace, RootName: testRootWeb,
	}}})
	fx.sc.applyComposerResult(session.Result{Kind: session.ResultCommands, Session: "s1", Commands: slashTestCommands(3)})
}

func suggestIDs(items []kit.SuggestItem) []string {
	ids := make([]string, 0, len(items))
	for _, it := range items {
		ids = append(ids, it.ID)
	}
	return ids
}

func TestDraftSlashListComesFromTheLastSessionOfTheSameSource(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, true)
	seedLastSessionCommands(fx)
	fx.sc.openDraft(testWorkspace)
	d := fx.c.draft
	d.vendor = client.VendorClaude
	d.rootSel = testRootWeb

	items := fx.c.draftCommandItems(fx.sc, "")
	want := []string{idDraftNote, cmdReview, "/security-review", "/pr-comments", cmdFugueState}
	if got := suggestIDs(items); !equalStrings(got, want) {
		t.Fatalf("draft commands = %v, want %v", got, want)
	}
	if !items[0].Disabled || items[0].Secondary != sourceLastRead {
		t.Fatalf("the menu header = %+v, want a disabled row naming %q", items[0], sourceLastRead)
	}
	if last := items[4]; !last.Disabled || last.Secondary != fugueDraftNote {
		t.Fatalf("/fugue: row = %+v, want it disabled in the draft", last)
	}
	if got := suggestIDs(fx.c.draftCommandItems(fx.sc, "sec")); !equalStrings(got, []string{idDraftNote, "/security-review"}) {
		t.Fatalf("filtered commands = %v", got)
	}

	// Another root has no remembered list: the hint row, and typing still works.
	d.rootSel = testMainRoot
	hint := fx.c.draftCommandItems(fx.sc, "")
	if len(hint) != 1 || hint[0].Label != hintCommandsLoad || !hint[0].Disabled {
		t.Fatalf("with no known list the menu = %+v, want the one disabled hint row", hint)
	}
	// So does another vendor in the first root.
	d.rootSel = testRootWeb
	d.vendor = client.VendorCodex
	if len(fx.c.draftCommandItems(fx.sc, "")) != 1 {
		t.Fatal("changing the vendor must switch the list")
	}
	d.vendor = client.VendorClaude
	if len(fx.c.draftCommandItems(fx.sc, "")) != 5 {
		t.Fatal("switching back must bring the list back")
	}
}

func TestDraftSlashMenuChoosesThenStartsTheSessionAndSendsTheCommand(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, true)
	seedLastSessionCommands(fx)
	fx.sc.openDraft(testWorkspace)
	d := fx.c.draft
	d.rootSel = testRootWeb
	h := newFrameRunner(t)
	frame := func() {
		h.frame(t, image.Pt(800, 600), func(gtx *layout.Context) {
			fx.c.layoutDraftComposer(h.env, gtx, fx.sc, true)
		})
	}
	frame()
	h.frame(t, image.Pt(800, 600), func(gtx *layout.Context) {
		fx.c.layoutDraftComposer(h.env, gtx, fx.sc, true)
		gtx.Execute(key.FocusCmd{Tag: d.area.Tag()})
	})
	h.router.Queue(key.EditEvent{Text: "/", Range: key.Range{}})
	h.router.Queue(key.SelectionEvent{Start: 1, End: 1})
	frame()
	frame()
	if !d.slash.IsOpen() {
		t.Fatal("typing / in the draft did not open the slash menu")
	}

	h.tapReturn(0)
	frame()
	if got := d.area.Text(); got != cmdReview {
		t.Fatalf("draft = %q after the choice, want the whole prompt %s", got, cmdReview)
	}
	if calls := fx.fake.taken(); len(calls) != 0 {
		t.Fatalf("choosing a command posted %+v", calls)
	}

	h.tapReturn(0)
	frame()
	calls := fx.awaitWrite()
	if len(calls) != 1 || calls[0].method != callStart {
		t.Fatalf("calls = %+v, want the session start first", calls)
	}
	fx.sc.applyPostResult(session.PostResult{
		Kind: session.PostStart, Started: startedID,
		StartedSession: client.Session{
			ID: startedID, Vendor: client.VendorClaude, State: stateReady,
			WorkspaceID: testWorkspace, RootName: testRootWeb,
		},
	})
	assertStartThenSendCalls(t, fx.awaitWrite(), cmdReview)
}
