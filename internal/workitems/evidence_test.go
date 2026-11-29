package workitems

import (
	"context"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vault"
)

const (
	testWS1      = "ws-1"
	testRepoA    = "repo-a"
	testRepoB    = "repo-b"
	testJiraSite = "acme.atlassian.net"
	testProj     = "PROJ"
	testPay      = "PAY"
	testSess1    = "sess-1"
	testPC1      = "PC-1"
	testBlocked  = "Blocked"
)

type fakeRootChecker struct {
	roots map[string]map[string]bool
}

func (f *fakeRootChecker) HasRoot(_ context.Context, workspaceID, rootName string) (bool, error) {
	return f.roots[workspaceID][rootName], nil
}

type workitemsFixture struct {
	store *Store
	vault *vault.Service
	clk   *clock.Fake
	roots *fakeRootChecker
}

func newWorkitemsFixture(t *testing.T) *workitemsFixture {
	t.Helper()
	db, err := storage.Open(t.Context(), filepath.Join(t.TempDir(), "workitems.db"))
	if err != nil {
		t.Fatalf("open storage: %v", err)
	}
	t.Cleanup(func() {
		if closeErr := db.Close(); closeErr != nil {
			t.Errorf("close db: %v", closeErr)
		}
	})
	clk := clock.NewFake(time.Date(2026, 11, 29, 10, 0, 0, 0, time.UTC))
	if migErr := storage.Migrate(t.Context(), db, clk); migErr != nil {
		t.Fatalf("migrate storage: %v", migErr)
	}
	v := cheapvault.Unlocked(t)
	roots := &fakeRootChecker{
		roots: map[string]map[string]bool{
			testWS1: {testRepoA: true, testRepoB: true},
			"ws-2":  {"repo-c": true},
		},
	}
	st, err := NewStore(db, v, clk, ids.NewUUIDv7(clk, ids.CryptoRandom{}), roots, nil)
	if err != nil {
		t.Fatalf("NewStore: %v", err)
	}
	return &workitemsFixture{store: st, vault: v, clk: clk, roots: roots}
}

func TestTHE01KeyDetectionAndMutationProbe(t *testing.T) {
	t.Parallel()
	sites := []string{testJiraSite}
	cases := []struct {
		name     string
		text     string
		wantKeys []KeyMatch
	}{
		{
			name: "known_project_matches",
			text: "Investigate PROJ-123 and feat/PROJ-456-retry",
			wantKeys: []KeyMatch{
				{Key: "PROJ-123", Project: testProj, Kind: MatchKindKey},
				{Key: "PROJ-456", Project: testProj, Kind: MatchKindKey},
			},
		},
		{name: "false_positives_ignored", text: "UTF-8, SHA-256, ISO-8601"},
		{
			name: "browse_url_adds_project",
			text: "See https://acme.atlassian.net/browse/PAY-42 then PAY-99",
			wantKeys: []KeyMatch{
				{Key: "PAY-42", Project: testPay, Site: testJiraSite, Kind: MatchKindURL},
				{Key: "PAY-99", Project: testPay, Kind: MatchKindKey},
			},
		},
		{name: "unconfigured_site_ignored", text: "See https://other.atlassian.net/browse/PAY-42"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := DetectKeys(tc.text, NewKnownProjects(testProj), sites)
			if diff := cmp.Diff(tc.wantKeys, got); diff != "" {
				t.Fatalf("DetectKeys mismatch (-want +got):\n%s", diff)
			}
		})
	}
	t.Run("mutation_probe_known_prefix_required", func(t *testing.T) {
		t.Parallel()
		falsePositives := "UTF-8 SHA-256 ISO-8601"
		if raw := jiraKeySearch.FindAllString(falsePositives, -1); len(raw) != 3 {
			t.Fatalf("expected raw pattern to match 3 tokens, got %v", raw)
		}
		if got := DetectKeys(falsePositives, NewKnownProjects(testProj), sites); len(got) != 0 {
			t.Fatalf("DetectKeys matched unknown prefixes: %+v", got)
		}
	})
}

func TestTHE02OwnerDismissedLinkRuleAndMutationProbe(t *testing.T) {
	t.Parallel()
	f := newWorkitemsFixture(t)
	ctx := t.Context()

	item, created, err := f.store.GetOrCreateJiraItem(ctx, testWS1, testJiraSite, "PROJ-123")
	if err != nil || !created {
		t.Fatalf("GetOrCreateJiraItem = (%+v, %v, %v)", item, created, err)
	}
	link, err := f.store.LinkItem(ctx, &LinkInput{
		ItemID: item.ItemID, TargetKind: TargetSession, TargetRef: testSess1, Source: LinkSourcePrompt, State: LinkStateLinked,
	})
	if err != nil || link.State != LinkStateLinked {
		t.Fatalf("LinkItem = (%+v, %v)", link, err)
	}
	dismissed, err := f.store.DismissLink(ctx, DismissInput{ItemID: item.ItemID, TargetKind: TargetSession, TargetRef: testSess1})
	if err != nil || dismissed.State != LinkStateDismissed || dismissed.Source != LinkSourceManual {
		t.Fatalf("DismissLink = (%+v, %v)", dismissed, err)
	}
	assertAutoSourcesDoNotRelink(t, f.store, item.ItemID)

	relinked, err := f.store.LinkItem(ctx, &LinkInput{
		ItemID: item.ItemID, TargetKind: TargetSession, TargetRef: testSess1, Source: LinkSourceManual, State: LinkStateLinked,
	})
	if err != nil || relinked.State != LinkStateLinked || relinked.Source != LinkSourceManual {
		t.Fatalf("manual relink = (%+v, %v)", relinked, err)
	}
}

func assertAutoSourcesDoNotRelink(t *testing.T, st *Store, itemID string) {
	t.Helper()
	autoSources := []LinkSource{
		LinkSourcePrompt, LinkSourceMCPRead, LinkSourceBranch, LinkSourcePR,
		LinkSourceMention, LinkSourceTeamProposal, LinkSourceTeamTask,
	}
	for _, src := range autoSources {
		got, err := st.LinkItem(t.Context(), &LinkInput{
			ItemID: itemID, TargetKind: TargetSession, TargetRef: testSess1, Source: src, State: LinkStateLinked,
		})
		if err != nil {
			t.Fatalf("LinkItem(%s): %v", src, err)
		}
		if got.State != LinkStateDismissed {
			t.Fatalf("source %s overwrote dismissed link: %+v", src, got)
		}
	}
}

func TestTHE05VaultLockedMetadataOnlyAndFailClosed(t *testing.T) {
	t.Parallel()
	f := newWorkitemsFixture(t)
	localID, jiraID := seedSealedItems(t, f)

	f.vault.Lock()
	assertLockedReadsMetadataOnly(t, f.store, localID, jiraID)
	assertLockedWritesFailClosed(t, f, localID, jiraID)
}

func seedSealedItems(t *testing.T, f *workitemsFixture) (string, string) {
	t.Helper()
	ctx := t.Context()
	local, err := f.store.CreateLocalItem(ctx, &CreateLocalInput{
		WorkspaceID: testWS1, WorkspaceName: "Pay Core", Title: "Secret local title",
	})
	if err != nil {
		t.Fatalf("CreateLocalItem: %v", err)
	}
	if _, stepErr := f.store.UpdateSteps(ctx, local.ItemID, local.Revision, []StepInput{{Content: "Secret step"}}); stepErr != nil {
		t.Fatalf("UpdateSteps: %v", stepErr)
	}
	if _, noteErr := f.store.UpdateNote(ctx, local.ItemID, 0, "Secret markdown note"); noteErr != nil {
		t.Fatalf("UpdateNote: %v", noteErr)
	}
	jiraItem, _, err := f.store.GetOrCreateJiraItem(ctx, testWS1, testJiraSite, "PROJ-77")
	if err != nil {
		t.Fatalf("GetOrCreateJiraItem: %v", err)
	}
	if snapErr := f.store.UpsertSnapshot(ctx, jiraItem.ItemID, &Snapshot{
		Source: SourceOAuth, StatusName: "In Progress", StatusCategory: StatusInProgress,
		FetchedAt: f.clk.Now(), Title: "Secret Jira title", Assignee: "alice",
		Fields: map[string]string{"Sprint": "S42"},
	}); snapErr != nil {
		t.Fatalf("UpsertSnapshot: %v", snapErr)
	}
	return local.ItemID, jiraItem.ItemID
}

func assertLockedReadsMetadataOnly(t *testing.T, st *Store, localID, jiraID string) {
	t.Helper()
	assertLockedLocalItem(t, st, localID)
	assertLockedJiraItem(t, st, jiraID)
	assertLockedListItems(t, st)
}

func assertLockedLocalItem(t *testing.T, st *Store, localID string) {
	t.Helper()
	got, err := st.GetWorkItem(t.Context(), localID)
	if err != nil || !got.VaultLocked || got.Key() != testPC1 || got.Title != "" || got.Steps != nil || got.Note != nil {
		t.Fatalf("locked local item = (%+v, %v)", got, err)
	}
}

func assertLockedJiraItem(t *testing.T, st *Store, jiraID string) {
	t.Helper()
	got, err := st.GetWorkItem(t.Context(), jiraID)
	if err != nil || !got.VaultLocked || got.Key() != "PROJ-77" || got.StatusCategory != StatusInProgress || got.Snapshot != nil {
		t.Fatalf("locked jira item = (%+v, %v)", got, err)
	}
}

func assertLockedListItems(t *testing.T, st *Store) {
	t.Helper()
	list, err := st.ListWorkItems(t.Context(), ListFilter{WorkspaceID: testWS1})
	if err != nil || len(list) != 2 {
		t.Fatalf("ListWorkItems while locked = (%+v, %v)", list, err)
	}
	for i := range list {
		if !list[i].VaultLocked || list[i].Title != "" || list[i].Snapshot != nil {
			t.Fatalf("locked summary leaked sealed fields: %+v", list[i])
		}
	}
}

func assertLockedWritesFailClosed(t *testing.T, f *workitemsFixture, localID, jiraID string) {
	t.Helper()
	ctx := t.Context()
	if _, err := f.store.CreateLocalItem(ctx, &CreateLocalInput{WorkspaceID: testWS1, Title: testBlocked}); errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("CreateLocalItem while locked code = %v", errcode.CodeOf(err))
	}
	if err := f.store.UpsertSnapshot(ctx, jiraID, &Snapshot{
		Source: SourceTranscript, StatusName: "Done", StatusCategory: StatusDone, FetchedAt: f.clk.Now().Add(time.Minute), Title: testBlocked,
	}); errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("UpsertSnapshot while locked code = %v", errcode.CodeOf(err))
	}
	if _, err := f.store.UpdateSteps(ctx, localID, 2, []StepInput{{Content: testBlocked}}); errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("UpdateSteps while locked code = %v", errcode.CodeOf(err))
	}
	if _, err := f.store.UpdateNote(ctx, localID, 1, testBlocked); errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("UpdateNote while locked code = %v", errcode.CodeOf(err))
	}
}

func TestTHE06ConfigValidationAndActivityOnlyMine(t *testing.T) {
	t.Parallel()
	if !IsActivityOnlyMine(&JiraConfig{Sites: []string{testJiraSite}, Projects: []string{testProj}}) {
		t.Fatal("expected omitted mine_jql to be activity-only")
	}
	valid := JiraConfig{
		Sites: []string{testJiraSite}, Projects: []string{testProj, "OPS_1"},
		MineJQL:  "assignee = currentUser()",
		MCPTools: []MCPToolConfig{{Match: "mcp__*__getJiraIssue", KeyInput: "issueIdOrKey"}},
	}
	if err := ValidateJiraConfig(&valid, true); err != nil {
		t.Fatalf("ValidateJiraConfig(valid): %v", err)
	}
	invalid := []struct {
		name       string
		cfg        JiraConfig
		hasMineJQL bool
	}{
		{"empty_mine_jql", JiraConfig{MineJQL: "  \t "}, true},
		{"bad_project", JiraConfig{Projects: []string{"bad"}}, false},
		{"empty_mcp_match", JiraConfig{MCPTools: []MCPToolConfig{{Match: "", KeyInput: "k"}}}, false},
		{"empty_mcp_key_input", JiraConfig{MCPTools: []MCPToolConfig{{Match: "m", KeyInput: " "}}}, false},
		{"site_not_bare_host", JiraConfig{Sites: []string{"https://acme.atlassian.net"}}, false},
	}
	for _, tc := range invalid {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			cfg := tc.cfg
			if err := ValidateJiraConfig(&cfg, tc.hasMineJQL); errcode.CodeOf(err) != errcode.WorkitemsConfigInvalid {
				t.Fatalf("CodeOf = %v, want %v", errcode.CodeOf(err), errcode.WorkitemsConfigInvalid)
			}
		})
	}
}

func TestTHE07DoneItemsStayListedAndArchiveRestorePreservesData(t *testing.T) {
	t.Parallel()
	f := newWorkitemsFixture(t)
	ctx := t.Context()

	item := seedDoneItemWithExtras(t, f)
	active, err := f.store.ListWorkItems(ctx, ListFilter{WorkspaceID: testWS1})
	if err != nil || len(active) != 1 || active[0].StatusCategory != StatusDone {
		t.Fatalf("ListWorkItems(done) = (%+v, %v)", active, err)
	}
	archived, err := f.store.ArchiveWorkItem(ctx, item.ItemID, item.Revision)
	if err != nil || archived.ArchivedAt == nil {
		t.Fatalf("ArchiveWorkItem = (%+v, %v)", archived, err)
	}
	if activeAfter, lErr := f.store.ListWorkItems(ctx, ListFilter{WorkspaceID: testWS1}); lErr != nil || len(activeAfter) != 0 {
		t.Fatalf("expected empty active list after archive, got (%+v, %v)", activeAfter, lErr)
	}
	restored, err := f.store.RestoreWorkItem(ctx, item.ItemID, archived.Revision)
	if err != nil || restored.ArchivedAt != nil {
		t.Fatalf("RestoreWorkItem = (%+v, %v)", restored, err)
	}
	assertRestoredExtrasIntact(t, &restored)
}

func assertRestoredExtrasIntact(t *testing.T, restored *WorkItem) {
	t.Helper()
	if len(restored.Links) != 1 || len(restored.Steps) != 1 {
		t.Fatalf("restore lost links or steps: %+v", restored)
	}
	if restored.Note == nil || restored.Note.Markdown != "Keep this note" {
		t.Fatalf("restore lost note: %+v", restored.Note)
	}
}

func seedDoneItemWithExtras(t *testing.T, f *workitemsFixture) WorkItem {
	t.Helper()
	ctx := t.Context()
	item, err := f.store.CreateLocalItem(ctx, &CreateLocalInput{
		WorkspaceID: testWS1, WorkspaceName: "Fugue Harness", Title: "Ship workitems owner",
	})
	if err != nil {
		t.Fatalf("CreateLocalItem: %v", err)
	}
	if _, linkErr := f.store.LinkItem(ctx, &LinkInput{
		ItemID: item.ItemID, TargetKind: TargetBranch, TargetRef: "feat/FUG-116", Source: LinkSourceBranch, State: LinkStateLinked,
	}); linkErr != nil {
		t.Fatalf("LinkItem: %v", linkErr)
	}
	item, err = f.store.UpdateSteps(ctx, item.ItemID, item.Revision, []StepInput{{Done: true, Content: "Write migration"}})
	if err != nil {
		t.Fatalf("UpdateSteps: %v", err)
	}
	if _, noteErr := f.store.UpdateNote(ctx, item.ItemID, 0, "Keep this note"); noteErr != nil {
		t.Fatalf("UpdateNote: %v", noteErr)
	}
	item, err = f.store.SetLocalStatus(ctx, item.ItemID, item.Revision, StatusDone)
	if err != nil {
		t.Fatalf("SetLocalStatus: %v", err)
	}
	return item
}

func TestLocalKeysDefaultPrefixOverrideCASAndConcurrency(t *testing.T) {
	t.Parallel()
	f := newWorkitemsFixture(t)
	if got := DefaultKeyPrefix("Pay Core Platform"); got != "PCP" {
		t.Fatalf("DefaultKeyPrefix = %q, want PCP", got)
	}
	assertBoardPrefixLifecycle(t, f.store)
	assertConcurrentUniqueKeys(t, f.store)
}

func assertBoardPrefixLifecycle(t *testing.T, st *Store) {
	t.Helper()
	ctx := t.Context()
	first, err := st.CreateLocalItem(ctx, &CreateLocalInput{WorkspaceID: testWS1, WorkspaceName: "Pay Core", Title: "First"})
	if err != nil || first.BoardKey != testPC1 {
		t.Fatalf("first = (%+v, %v)", first, err)
	}
	board, err := st.GetBoard(ctx, testWS1)
	if err != nil || board.KeyPrefix != "PC" || board.NextNumber != 2 {
		t.Fatalf("GetBoard = (%+v, %v)", board, err)
	}
	assertBoardPrefixCASAndNoRewrite(t, st, first.ItemID, board.Revision)
}

func assertBoardPrefixCASAndNoRewrite(t *testing.T, st *Store, firstID string, rev uint64) {
	t.Helper()
	ctx := t.Context()
	if _, sErr := st.SetBoardKeyPrefix(ctx, testWS1, testPay, 99); errcode.CodeOf(sErr) != errcode.WorkitemsRevisionConflict {
		t.Fatalf("stale SetBoardKeyPrefix code = %v", errcode.CodeOf(sErr))
	}
	board, err := st.SetBoardKeyPrefix(ctx, testWS1, testPay, rev)
	if err != nil || board.KeyPrefix != testPay {
		t.Fatalf("SetBoardKeyPrefix = (%+v, %v)", board, err)
	}
	if reloaded, rErr := st.GetWorkItem(ctx, firstID); rErr != nil || reloaded.BoardKey != testPC1 {
		t.Fatalf("existing key changed: (%+v, %v)", reloaded, rErr)
	}
	second, err := st.CreateLocalItem(ctx, &CreateLocalInput{WorkspaceID: testWS1, KeyPrefixOverride: testPay, Title: "Second"})
	if err != nil || second.BoardKey != "PAY-2" {
		t.Fatalf("second = (%+v, %v)", second, err)
	}
}

func assertConcurrentUniqueKeys(t *testing.T, st *Store) {
	t.Helper()
	const workers = 12
	var wg sync.WaitGroup
	keys := make([]string, workers)
	errs := make([]error, workers)
	for i := range workers {
		wg.Add(1)
		go func(idx int) {
			defer wg.Done()
			it, cErr := st.CreateLocalItem(t.Context(), &CreateLocalInput{
				WorkspaceID: "ws-conc", KeyPrefixOverride: "CONC", Title: "Concurrent",
			})
			keys[idx] = it.BoardKey
			errs[idx] = cErr
		}(i)
	}
	wg.Wait()
	for i, cErr := range errs {
		if cErr != nil {
			t.Fatalf("concurrent create %d failed: %v", i, cErr)
		}
	}
	slices.Sort(keys)
	for i := 1; i < len(keys); i++ {
		if keys[i] == keys[i-1] {
			t.Fatalf("duplicate concurrent key %q in %v", keys[i], keys)
		}
	}
}

func TestOwnerMutationsCASAndRootsValidation(t *testing.T) {
	t.Parallel()
	f := newWorkitemsFixture(t)
	ctx := t.Context()

	item, err := f.store.CreateLocalItem(ctx, &CreateLocalInput{WorkspaceID: testWS1, WorkspaceName: "Alpha", Title: "CAS"})
	if err != nil {
		t.Fatalf("CreateLocalItem: %v", err)
	}
	if _, rErr := f.store.SetRoots(ctx, item.ItemID, item.Revision, []string{testRepoA, "missing"}); errcode.CodeOf(rErr) != errcode.WorkitemsRootNotInWorkspace {
		t.Fatalf("SetRoots(invalid) code = %v", errcode.CodeOf(rErr))
	}
	if afterFail, gErr := f.store.GetWorkItem(ctx, item.ItemID); gErr != nil || len(afterFail.Roots) != 0 || afterFail.Revision != item.Revision {
		t.Fatalf("SetRoots(invalid) mutated item: (%+v, %v)", afterFail, gErr)
	}
	if item, err = f.store.SetRoots(ctx, item.ItemID, item.Revision, []string{testRepoA, testRepoB}); err != nil || !slices.Equal(item.Roots, []string{testRepoA, testRepoB}) {
		t.Fatalf("SetRoots(valid) = (%+v, %v)", item, err)
	}
	if _, sErr := f.store.UpdateSteps(ctx, item.ItemID, item.Revision-1, []StepInput{{Content: "step"}}); errcode.CodeOf(sErr) != errcode.WorkitemsRevisionConflict {
		t.Fatalf("stale UpdateSteps code = %v", errcode.CodeOf(sErr))
	}
	if _, nErr := f.store.UpdateNote(ctx, item.ItemID, 1, "nope"); errcode.CodeOf(nErr) != errcode.WorkitemsRevisionConflict {
		t.Fatalf("stale UpdateNote code = %v", errcode.CodeOf(nErr))
	}
	if _, nErr := f.store.UpdateNote(ctx, item.ItemID, 0, strings.Repeat("x", MaxNoteBytes+1)); errcode.CodeOf(nErr) != errcode.InvalidArgument {
		t.Fatalf("oversized note code = %v", errcode.CodeOf(nErr))
	}
	assertSnapshotPrecedenceAndKnownProjects(t, f)
}

func assertSnapshotPrecedenceAndKnownProjects(t *testing.T, f *workitemsFixture) {
	t.Helper()
	ctx := t.Context()
	jiraItem, _, err := f.store.GetOrCreateJiraItem(ctx, testWS1, testJiraSite, "OPS-5")
	if err != nil {
		t.Fatalf("GetOrCreateJiraItem: %v", err)
	}
	t0 := f.clk.Now()
	if sErr := f.store.UpsertSnapshot(ctx, jiraItem.ItemID, &Snapshot{
		Source: SourceTranscript, StatusName: "Open", StatusCategory: StatusTodo, FetchedAt: t0, Title: "From transcript",
	}); sErr != nil {
		t.Fatalf("UpsertSnapshot(transcript): %v", sErr)
	}
	if sErr := f.store.UpsertSnapshot(ctx, jiraItem.ItemID, &Snapshot{
		Source: SourceOAuth, StatusName: "In Review", StatusCategory: StatusInProgress, FetchedAt: t0, Title: "From oauth",
	}); sErr != nil {
		t.Fatalf("UpsertSnapshot(oauth): %v", sErr)
	}
	if sErr := f.store.UpsertSnapshot(ctx, jiraItem.ItemID, &Snapshot{
		Source: SourceOAuth, StatusName: "Stale", StatusCategory: StatusDone, FetchedAt: t0.Add(-time.Minute), Title: "Older",
	}); sErr != nil {
		t.Fatalf("UpsertSnapshot(older): %v", sErr)
	}
	gotJira, err := f.store.GetWorkItem(ctx, jiraItem.ItemID)
	if err != nil || gotJira.Snapshot == nil || gotJira.Snapshot.Title != "From oauth" || gotJira.Snapshot.Source != SourceOAuth {
		t.Fatalf("snapshot precedence failed: %+v", gotJira.Snapshot)
	}
	kp, err := f.store.KnownProjects(ctx, []string{"CFG"})
	if err != nil || !kp.Has("CFG") || !kp.Has("OPS") {
		t.Fatalf("KnownProjects missing expected prefixes: err=%v", err)
	}
}
