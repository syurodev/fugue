package appwin

import (
	"errors"
	"fmt"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/workspace"
)

// The workspace-settings dialog tests (FUG-120): the dialog prefills every
// current root, Save runs one chain — the name, then removes, then updates,
// then adds, in list order within each group — each step a compare-and-swap
// on the hash the step before returned; ✕ on an existing root asks first and
// cancel leaves it; a new row is removed without asking; Save with no
// changes posts nothing; a partway failure keeps the error on its row and a
// retry resumes there; a stale hash shows the error at the top with Reload,
// which refills the dialog from the current detail.

const (
	// testSetName and testSetHashDet are the three-root detail's name and
	// hash; the rest are the hashes the save-chain steps script.
	testSetName      = "fsap"
	testSetHashDet   = "hash-fsap"
	testSetHash1     = "hash-set-1"
	testSetHash2     = "hash-set-2"
	testSetHash3     = "hash-set-3"
	testSetHash4     = "hash-set-4"
	testSetHash5     = "hash-set-5"
	testSetNextName  = "fsap-next"
	testSetHashFresh = "hash-fresh"
	testSetDocsNext  = "docs-next"
	testSetRootDocs  = "docs"
	testSetDocsPath  = "/srv/repos/docs"
	testSetAPIPath   = "/srv/repos/api"
)

// errSetStale is the typed stale-hash answer the save chain tests play;
// errors.Is matches client.ErrWorkspaceConfigChanged through the mutator's
// wrapping, the way the host's real answer does.
var errSetStale = fmt.Errorf("update workspace configuration: %w", &client.WorkspaceConfigConflictError{Cause: errWorkspaceScripted})

// wsSettingsDetail is the three-root detail the settings tests open on.
func wsSettingsDetail() *workspace.Detail {
	return &workspace.Detail{
		ID: "w1", Name: testSetName, ConfigHash: testSetHashDet,
		Roots: []workspace.Root{
			{Name: testRootAPI, Path: testSetAPIPath, Access: "rw"},
			{Name: testRootWeb, Path: testRootWebPath, Access: "ro"},
			{Name: testSetRootDocs, Path: testSetDocsPath, Access: "rw"},
		},
	}
}

// openSettingsOn feeds the workspace list and detail and opens the settings
// dialog on them.
func openSettingsOn(t *testing.T, sc *screens, det *workspace.Detail) {
	t.Helper()
	feedSnapshot(sc, topicSnapshot(t, []workspace.Summary{{ID: det.ID, Name: det.Name}}))
	sc.workspaces.ApplyDetail(det)
	sc.dlg.set.openFor(sc, det)
}

// TestSettingsDialogListsEveryCurrentRoot pins the prefill: every root of the
// detail is a row with its name, path and access, nothing marked removed, and
// Save reports no changes.
func TestSettingsDialogListsEveryCurrentRoot(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	det := wsSettingsDetail()
	openSettingsOn(t, sc, det)

	f := &sc.dlg.set.folders
	if len(f.rows) != 3 {
		t.Fatalf("rows = %d, want the detail's three roots", len(f.rows))
	}
	for i, root := range det.Roots {
		row := f.rows[i]
		if row.name.Text() != root.Name || row.path != root.Path || row.accessSel != root.Access {
			t.Fatalf("row %d = (%q, %q, %q), want root %+v", i, row.name.Text(), row.path, row.accessSel, root)
		}
		if row.origin == nil || row.origin.Name != root.Name {
			t.Fatalf("row %d carries no origin for root %+v", i, root)
		}
		if row.removed || row.confirming {
			t.Fatalf("row %d opened removed or confirming", i)
		}
	}
	if sc.dlg.set.name.Text() != det.Name {
		t.Fatalf("name field = %q, want the workspace's name", sc.dlg.set.name.Text())
	}
	if sc.dlg.set.changed() {
		t.Fatal("a fresh open reports changes")
	}
}

// TestSettingsDialogSaveSendsStepsInOrder pins the save chain (FUG-120): the
// name first, then the removes, then the updates, then the adds, rows in
// list order within each group, every step carrying the hash the step
// before returned, and the dialog closes when the last step lands.
func TestSettingsDialogSaveSendsStepsInOrder(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	rec := &recordingMutatorClient{
		readRes:   client.Workspace{ID: "w1", ConfigHash: testSetHashDet, RawTOML: []byte("name = \"" + testSetName + "\"\n")},
		renameRes: client.Workspace{ID: "w1", ConfigHash: testSetHash1},
		removeRes: client.Workspace{ID: "w1", ConfigHash: testSetHash2},
		updateRes: []client.Workspace{
			{ID: "w1", ConfigHash: testSetHash3},
			{ID: "w1", ConfigHash: testSetHash4},
		},
		addRes: []client.Workspace{
			{ID: "w1", ConfigHash: testSetHash5},
		},
	}
	startTestMutator(t, sc, rec)
	det := wsSettingsDetail()
	openSettingsOn(t, sc, det)

	f := &sc.dlg.set.folders
	sc.dlg.set.name.SetText(testSetNextName) // the name step
	sc.dlg.set.beginRemove(1)                // web: asks first
	sc.dlg.set.confirmRemove(1)
	f.rows[0].accessSel = "ro"              // an update on api
	f.rows[2].name.SetText(testSetDocsNext) // an update on docs
	f.addPath("/srv/new")                   // an add
	sc.dlg.set.submit(sc)

	// Step 1: the name, against the detail's hash.
	if diff := cmp.Diff(workspace.Mutation{
		Kind: workspace.MutRename, WorkspaceID: "w1", Name: testSetNextName, ExpectedHash: testSetHashDet,
	}, postChainStep(t, sc)); diff != "" {
		t.Fatalf("first step mismatch (-want +got):\n%s", diff)
	}

	// Step 2: the remove, with the hash the rename returned.
	if diff := cmp.Diff(workspace.Mutation{
		Kind: workspace.MutRemoveRoot, WorkspaceID: "w1", Name: testRootWeb, ExpectedHash: testSetHash1,
	}, postChainStep(t, sc)); diff != "" {
		t.Fatalf("second step mismatch (-want +got):\n%s", diff)
	}

	// Steps 3 and 4: the updates, in list order.
	if diff := cmp.Diff(workspace.Mutation{
		Kind: workspace.MutUpdateRoot, WorkspaceID: "w1", Name: testRootAPI, NewName: testRootAPI,
		Path: testSetAPIPath, Access: "ro", ExpectedHash: testSetHash2,
	}, postChainStep(t, sc)); diff != "" {
		t.Fatalf("third step mismatch (-want +got):\n%s", diff)
	}
	if diff := cmp.Diff(workspace.Mutation{
		Kind: workspace.MutUpdateRoot, WorkspaceID: "w1", Name: testSetRootDocs, NewName: testSetDocsNext,
		Path: testSetDocsPath, Access: "rw", ExpectedHash: testSetHash3,
	}, postChainStep(t, sc)); diff != "" {
		t.Fatalf("fourth step mismatch (-want +got):\n%s", diff)
	}

	// Step 5: the add, with the hash the last update returned.
	if diff := cmp.Diff(workspace.Mutation{
		Kind: workspace.MutAddRoot, WorkspaceID: "w1", Name: "new", Path: "/srv/new",
		Access: "rw", ExpectedHash: testSetHash4,
	}, postChainStep(t, sc)); diff != "" {
		t.Fatalf("fifth step mismatch (-want +got):\n%s", diff)
	}

	if sc.dlg.set.dialog.IsOpen() {
		t.Fatal("the settings dialog outlived its save")
	}
	if len(rec.calls) != 5 { // the rename's config post, the remove, two updates, the add
		t.Fatalf("client calls = %+v, want the rename's post plus three root changes", rec.calls)
	}
}

// postChainStep takes the chain's next result and folds it into the window,
// returning the mutation that was posted.
func postChainStep(t *testing.T, sc *screens) workspace.Mutation {
	t.Helper()
	res := waitMutResult(t, sc.wsMut)
	sc.update(nil, nil, nil, []workspace.MutResult{res})
	return res.Mutation
}

// TestSettingsDialogPartwayFailureKeepsRowErrorAndRetryResumes pins the
// partway failure: the dialog stays open with the host's typed error on the
// failing row, and a retry posts that step alone, with the hash the step
// before it returned.
func TestSettingsDialogPartwayFailureKeepsRowErrorAndRetryResumes(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	rec := &recordingMutatorClient{
		readRes:   client.Workspace{ID: "w1", ConfigHash: testSetHashDet, RawTOML: []byte("name = \"" + testSetName + "\"\n")},
		renameRes: client.Workspace{ID: "w1", ConfigHash: testSetHash1},
		removeRes: client.Workspace{ID: "w1", ConfigHash: testSetHash2},
		updateRes: []client.Workspace{{ID: "w1", ConfigHash: testSetHash3}},
		updateErr: errRootInvalid,
	}
	startTestMutator(t, sc, rec)
	det := wsSettingsDetail()
	openSettingsOn(t, sc, det)

	sc.dlg.set.name.SetText(testSetNextName)
	sc.dlg.set.beginRemove(1)
	sc.dlg.set.confirmRemove(1)
	f := &sc.dlg.set.folders
	f.rows[0].accessSel = "ro"
	sc.dlg.set.submit(sc)

	res := waitMutResult(t, sc.wsMut)
	res.NewHash = testSetHash1
	sc.update(nil, nil, nil, []workspace.MutResult{res}) // the rename lands
	res = waitMutResult(t, sc.wsMut)
	res.NewHash = testSetHash2
	sc.update(nil, nil, nil, []workspace.MutResult{res}) // the remove lands
	res = waitMutResult(t, sc.wsMut)
	if res.Err == nil {
		t.Fatal("the scripted update did not fail")
	}
	sc.update(nil, nil, nil, []workspace.MutResult{res})

	if !sc.dlg.set.dialog.IsOpen() {
		t.Fatal("the settings dialog closed on a partway failure")
	}
	if got := f.rows[0].err; got == "" {
		t.Fatal("the failing row shows no error")
	}
	// Save stays enabled after the failure: retry must remain possible.
	if !sc.dlg.set.changed() {
		t.Fatal("the failed step disabled Save")
	}

	rec.updateErr = nil
	sc.dlg.set.submit(sc) // the retry
	res = waitMutResult(t, sc.wsMut)
	if res.Mutation.Kind != workspace.MutUpdateRoot || res.Mutation.Name != testRootAPI ||
		res.Mutation.Access != "ro" || res.Mutation.ExpectedHash != testSetHash2 {
		t.Fatalf("retry step = %+v, want api's update with the remove's hash", res.Mutation)
	}
	res.NewHash = testSetHash3
	sc.update(nil, nil, nil, []workspace.MutResult{res})
	if sc.dlg.set.dialog.IsOpen() {
		t.Fatal("the settings dialog outlived the retry's success")
	}
}

// TestSettingsDialogNameFailureShowsUnderTheField pins the name step's error
// routing: a failure that is not a stale hash shows under the name field,
// and a retry resumes at the name step alone.
func TestSettingsDialogNameFailureShowsUnderTheField(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	rec := &recordingMutatorClient{
		readRes:   client.Workspace{ID: "w1", ConfigHash: testSetHashDet, RawTOML: []byte("name = \"" + testSetName + "\"\n")},
		renameErr: errRootInvalid,
	}
	startTestMutator(t, sc, rec)
	openSettingsOn(t, sc, wsSettingsDetail())

	sc.dlg.set.name.SetText(testSetNextName)
	sc.dlg.set.submit(sc)
	res := waitMutResult(t, sc.wsMut)
	sc.update(nil, nil, nil, []workspace.MutResult{res})

	if !sc.dlg.set.dialog.IsOpen() {
		t.Fatal("the settings dialog closed on the name failure")
	}
	if sc.dlg.set.nameErr == "" {
		t.Fatal("the name failure is not shown under the field")
	}
	if sc.dlg.set.topErr != "" {
		t.Fatalf("a non-stale name failure raised the top error %q", sc.dlg.set.topErr)
	}

	sc.dlg.set.submit(sc)
	res = waitMutResult(t, sc.wsMut)
	if res.Mutation.Kind != workspace.MutRename || res.Mutation.Name != testSetNextName {
		t.Fatalf("retry = %+v, want the rename alone", res.Mutation)
	}
}

// TestSettingsDialogRemoveAsksFirstAndCancelLeavesIt pins the confirmation:
// ✕ on an existing root asks first, the row stays until confirmed, and a
// cancelled confirmation leaves the row and reports no changes.
func TestSettingsDialogRemoveAsksFirstAndCancelLeavesIt(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	rec := &recordingMutatorClient{}
	startTestMutator(t, sc, rec)
	openSettingsOn(t, sc, wsSettingsDetail())
	f := &sc.dlg.set.folders

	sc.dlg.set.beginRemove(1)
	if !f.rows[1].confirming {
		t.Fatal("✕ on an existing root did not ask first")
	}
	if f.rows[1].removed {
		t.Fatal("the row was marked removed before the confirmation")
	}
	sc.dlg.set.cancelRemove(1)
	if f.rows[1].confirming || f.rows[1].removed {
		t.Fatal("a cancelled confirmation left the row marked")
	}
	if sc.dlg.set.changed() {
		t.Fatal("a cancelled confirmation reports changes")
	}
	select {
	case res := <-sc.wsMut.Results():
		t.Fatalf("a cancelled confirmation posted %+v", res.Mutation)
	default:
	}
}

// TestSettingsDialogConfirmRemovesOnlyOnSave pins the other half: the
// confirmation marks the row removed, Save alone applies it, and Undo
// restores the row.
func TestSettingsDialogConfirmRemovesOnlyOnSave(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	rec := &recordingMutatorClient{removeRes: client.Workspace{ID: "w1", ConfigHash: testSetHash1}}
	startTestMutator(t, sc, rec)
	det := wsSettingsDetail()
	openSettingsOn(t, sc, det)
	f := &sc.dlg.set.folders

	sc.dlg.set.beginRemove(2)
	sc.dlg.set.confirmRemove(2)
	if !f.rows[2].removed || f.rows[2].confirming {
		t.Fatal("the confirmation did not mark the row removed")
	}
	if !sc.dlg.set.changed() {
		t.Fatal("a marked removal reports no changes")
	}
	sc.dlg.set.undoRemoved(2)
	if f.rows[2].removed {
		t.Fatal("undo did not restore the row")
	}
	if sc.dlg.set.changed() {
		t.Fatal("an undone removal reports changes")
	}

	sc.dlg.set.beginRemove(2)
	sc.dlg.set.confirmRemove(2)
	sc.dlg.set.submit(sc)
	res := waitMutResult(t, sc.wsMut)
	if res.Mutation.Kind != workspace.MutRemoveRoot || res.Mutation.Name != testSetRootDocs ||
		res.Mutation.ExpectedHash != det.ConfigHash {
		t.Fatalf("save = %+v, want docs' remove with the detail's hash", res.Mutation)
	}
	res.NewHash = testSetHash1
	sc.update(nil, nil, nil, []workspace.MutResult{res})
	if sc.dlg.set.dialog.IsOpen() {
		t.Fatal("the settings dialog outlived its save")
	}
}

// TestSettingsDialogNewRowRemovedWithoutAsking pins the new-row rule: ✕ on a
// row the save has not created removes it at once, without a confirmation.
func TestSettingsDialogNewRowRemovedWithoutAsking(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	openSettingsOn(t, sc, wsSettingsDetail())
	f := &sc.dlg.set.folders

	f.addPath("/srv/new")
	sc.dlg.set.beginRemove(3)
	if len(f.rows) != 3 {
		t.Fatalf("rows = %d, want the new row gone", len(f.rows))
	}
	for _, row := range f.rows {
		if row.confirming {
			t.Fatal("removing a new row asked first")
		}
	}
	if sc.dlg.set.changed() {
		t.Fatal("an added-then-removed row reports changes")
	}
}

// TestSettingsDialogSaveDisabledWithoutChanges pins the save rule: with
// nothing changed, Save is disabled and a submit posts nothing.
func TestSettingsDialogSaveDisabledWithoutChanges(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	rec := &recordingMutatorClient{}
	startTestMutator(t, sc, rec)
	openSettingsOn(t, sc, wsSettingsDetail())

	if sc.dlg.set.changed() {
		t.Fatal("a fresh dialog reports changes")
	}
	sc.dlg.set.submit(sc)
	select {
	case res := <-sc.wsMut.Results():
		t.Fatalf("an unchanged dialog posted %+v", res.Mutation)
	default:
	}
}

// TestSettingsDialogStaleHashShowsTopErrorAndReloadRefills pins the stale
// path: a compare-and-swap refusal on the save chain shows the host's
// message at the top with a Reload action, the dialog stays open while the
// chain waits, and Reload refills the dialog from the refreshed detail so
// Save posts against the fresh hash.
func TestSettingsDialogStaleHashShowsTopErrorAndReloadRefills(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	rec := &recordingMutatorClient{
		readRes:   client.Workspace{ID: "w1", ConfigHash: testSetHashDet, RawTOML: []byte("name = \"" + testSetName + "\"\n")},
		renameErr: errSetStale,
	}
	startTestMutator(t, sc, rec)
	det := wsSettingsDetail()
	openSettingsOn(t, sc, det)

	sc.dlg.set.name.SetText(testSetNextName)
	sc.dlg.set.beginRemove(1)
	sc.dlg.set.confirmRemove(1)
	sc.dlg.set.submit(sc)
	res := waitMutResult(t, sc.wsMut)
	sc.update(nil, nil, nil, []workspace.MutResult{res})

	if !sc.dlg.set.dialog.IsOpen() {
		t.Fatal("the settings dialog closed on the stale hash")
	}
	if sc.dlg.set.topErr == "" {
		t.Fatal("the stale hash is not shown at the top")
	}
	if sc.dlg.set.nameErr != "" {
		t.Fatalf("the stale hash landed under the name field as %q", sc.dlg.set.nameErr)
	}

	// The out-of-band edit fires the topic event and drops the detail; the
	// dialog stays open because its chain still waits, and the fresh read
	// re-arms on its own.
	feedEvent(sc, workspace.EventConfigChanged, topicSummary(t, workspace.Summary{ID: "w1", Name: testSetName, ConfigRevision: 2}))
	fresh := wsSettingsDetail()
	fresh.ConfigHash, fresh.ConfigRevision = testSetHashFresh, 2
	fresh.Generation = sc.workspaces.Generation("w1")
	sc.workspaces.ApplyDetail(fresh)
	if !sc.dlg.set.reload(sc) {
		t.Fatal("reload did not run with a fresh detail present")
	}
	if sc.dlg.set.topErr != "" {
		t.Fatal("reload left the top error showing")
	}
	if sc.dlg.set.name.Text() != testSetName || sc.dlg.set.changed() {
		t.Fatalf("reload left name %q with changes %v, want the fresh detail's", sc.dlg.set.name.Text(), sc.dlg.set.changed())
	}
	res = reloadAndSave(t, sc, rec, fresh)
	if res.Mutation.ExpectedHash != fresh.ConfigHash {
		t.Fatalf("save after reload = %+v, want the fresh detail's hash", res.Mutation)
	}
	if sc.dlg.set.dialog.IsOpen() {
		t.Fatal("the settings dialog outlived its save")
	}
}

// reloadAndSave finishes a stale-dialog test: the fake answers the fresh
// read, Save reposts the rename, and the result is folded into the window.
func reloadAndSave(t *testing.T, sc *screens, rec *recordingMutatorClient, fresh *workspace.Detail) workspace.MutResult {
	t.Helper()
	rec.renameErr = nil
	// The refreshed read now carries the fresh hash the chain re-opened on.
	rec.readRes = client.Workspace{ID: "w1", ConfigHash: fresh.ConfigHash, RawTOML: []byte("name = \"" + testSetName + "\"\n")}
	rec.renameRes = client.Workspace{ID: "w1", ConfigHash: testSetHash1}
	sc.dlg.set.name.SetText(testSetNextName)
	sc.dlg.set.submit(sc)
	res := waitMutResult(t, sc.wsMut)
	res.NewHash = testSetHash1
	sc.update(nil, nil, nil, []workspace.MutResult{res})
	return res
}

// TestSettingsDialogRenameStaleReadShowsTopErrorAndReload pins the rename's
// own compare-and-swap check (FUG-120 round 2): when the config the
// rename reads no longer carries the hash the chain opened with, the step
// fails as stale before posting, the dialog shows the host's stale message
// at the top, and Reload refills from the refreshed detail so Save then
// posts against the fresh hash.
func TestSettingsDialogRenameStaleReadShowsTopErrorAndReload(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	rec := &recordingMutatorClient{
		// The read answers a workspace that changed elsewhere since the
		// detail landed: its hash differs from the chain's hash.
		readRes: client.Workspace{ID: "w1", ConfigHash: "hash-elsewhere", RawTOML: []byte("name = \"" + testSetName + "\"\n")},
	}
	startTestMutator(t, sc, rec)
	det := wsSettingsDetail()
	openSettingsOn(t, sc, det)

	sc.dlg.set.name.SetText(testSetNextName)
	sc.dlg.set.submit(sc)
	res := waitMutResult(t, sc.wsMut)
	sc.update(nil, nil, nil, []workspace.MutResult{res})

	if !sc.dlg.set.dialog.IsOpen() {
		t.Fatal("the settings dialog closed on the stale read")
	}
	if sc.dlg.set.topErr == "" {
		t.Fatal("the stale read is not shown at the top")
	}
	if sc.dlg.set.nameErr != "" {
		t.Fatalf("the stale read landed under the name field as %q", sc.dlg.set.nameErr)
	}
	if len(rec.calls) != 0 {
		t.Fatalf("a stale read posted %+v, want nothing", rec.calls)
	}
	if !sc.dlg.set.changed() {
		t.Fatal("the stale step disabled Save")
	}

	// The refreshed detail lands; Reload refills the dialog from it, and
	// Save then posts the rename with the fresh hash.
	fresh := wsSettingsDetail()
	fresh.ConfigHash, fresh.ConfigRevision = testSetHashFresh, 2
	fresh.Generation = sc.workspaces.Generation("w1")
	sc.workspaces.ApplyDetail(fresh)

	if !sc.dlg.set.reload(sc) {
		t.Fatal("reload did not run with a fresh detail present")
	}
	rec.readRes = client.Workspace{ID: "w1", ConfigHash: testSetHashFresh, RawTOML: []byte("name = \"" + testSetName + "\"\n")}
	rec.renameRes = client.Workspace{ID: "w1", ConfigHash: testSetHash1}
	sc.dlg.set.name.SetText(testSetNextName)
	sc.dlg.set.submit(sc)
	res = waitMutResult(t, sc.wsMut)
	if res.Mutation.Kind != workspace.MutRename || res.Mutation.ExpectedHash != fresh.ConfigHash {
		t.Fatalf("save after reload = %+v, want the fresh detail's hash", res.Mutation)
	}
	res.NewHash = testSetHash1
	sc.update(nil, nil, nil, []workspace.MutResult{res})
	if sc.dlg.set.dialog.IsOpen() {
		t.Fatal("the settings dialog outlived its save")
	}
}

// TestSettingsDialogUndoStaleHashWaitsForTheDetail pins Reload while the
// refreshed detail has not landed yet: the action reports that it waits and
// the dialog stays on the error until a later reload runs.
func TestSettingsDialogUndoStaleHashWaitsForTheDetail(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	rec := &recordingMutatorClient{
		readRes:   client.Workspace{ID: "w1", ConfigHash: testSetHashDet, RawTOML: []byte("name = \"" + testSetName + "\"\n")},
		renameErr: errSetStale,
	}
	startTestMutator(t, sc, rec)
	openSettingsOn(t, sc, wsSettingsDetail())

	sc.dlg.set.name.SetText(testSetNextName)
	sc.dlg.set.submit(sc)
	res := waitMutResult(t, sc.wsMut)
	sc.update(nil, nil, nil, []workspace.MutResult{res})
	if sc.dlg.set.topErr == "" {
		t.Fatal("the stale hash is not shown at the top")
	}

	feedEvent(sc, workspace.EventConfigChanged, topicSummary(t, workspace.Summary{ID: "w1", Name: testSetName, ConfigRevision: 2}))
	if sc.dlg.set.reload(sc) {
		t.Fatal("reload ran without a fresh detail")
	}
	if sc.dlg.set.topErr == "" {
		t.Fatal("the top error cleared before the detail landed")
	}
}

// TestSettingsDialogBlocksSubmitWithoutDetail pins the empty-hash guard: a
// dialog whose workspace detail carries no hash posts nothing.
func TestSettingsDialogBlocksSubmitWithoutDetail(t *testing.T) {
	t.Parallel()
	sc, _ := newTestScreens(t)
	rec := &recordingMutatorClient{}
	startTestMutator(t, sc, rec)
	emptyDet := &workspace.Detail{ID: "w1", Name: testDetName, ConfigHash: ""}
	openSettingsOn(t, sc, emptyDet)
	f := &sc.dlg.set.folders
	f.addPath("/srv/new")
	sc.dlg.set.name.SetText("renamed")

	sc.dlg.set.submit(sc)
	select {
	case res := <-sc.wsMut.Results():
		t.Fatalf("an empty-hash dialog posted %+v", res.Mutation)
	default:
	}
	if sc.dlg.set.topErr == "" {
		t.Fatal("the empty-hash guard shows no failure")
	}
}

// errWorkspaceScripted stands in for the scripted host refusal the settings
// tests wrap; the typed stale error above needs a cause.
var errWorkspaceScripted = errors.New("workspace configuration hash does not match expected_hash")
