package app

import (
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/vendorstore"
)

// The cases below port the TypeScript tests the sidebar's logic moved from
// (frameModel.test.ts, sessionListModel.test.ts, sidebarTree.test.ts; FUG-392).

const (
	treeWorkspace     = "ws1"
	treeSonnet        = "sonnet"
	closeVendor       = vendorExitNoticeCode
	closeUser         = "user_request"
	closeHost         = "host_stop"
	idLead            = "lead"
	idOne             = "m1"
	idTwo             = "m2"
	idLone            = "lone"
	keyLead           = "l:lead"
	keyOne            = "s:m1"
	keyTwo            = "s:m2"
	keyLone           = "s:lone"
	branchMain        = "main"
	twoRequests       = "2 requests"
	midwayID          = "midway"
	detailStarting    = "starting"
	detailVaultLocked = "vault locked"
)

func treeNow() time.Time { return time.Date(2026, 12, 7, 12, 0, 0, 0, time.UTC) }

func ago(d time.Duration) string { return treeNow().Add(-d).Format(time.RFC3339) }

func sess(id string, over func(*VendorSessionView)) VendorSessionView {
	v := VendorSessionView{
		ID: id, Vendor: VendorClaude, State: vendorstore.StateReady, WorkspaceID: treeWorkspace, RootName: "desktop", Model: treeSonnet,
		CreatedAt: ago(5 * time.Hour), UpdatedAt: ago(2 * time.Hour),
	}
	if over != nil {
		over(&v)
	}
	return v
}

func inState(state string) func(*VendorSessionView) {
	return func(v *VendorSessionView) { v.State = state }
}

func waitingFor(reason string) func(*VendorSessionView) {
	return func(v *VendorSessionView) { v.State, v.WaitingReason = vendorstore.StateWaiting, reason }
}

func TestSessionStatus(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name       string
		mutate     func(*VendorSessionView)
		pending    int
		wantStatus SessionStatus
		wantDetail string
	}{
		{"reads ready", nil, 0, SessionStatusReady, ""},
		{"reads running", inState(vendorstore.StateRunning), 0, SessionStatusRunning, ""},
		{"reads starting", inState(vendorstore.StateStarting), 0, SessionStatusRunning, detailStarting},
		{"awaiting approval", inState(vendorstore.StateAwaitingApproval), 0, SessionStatusNeedsApproval, ""},
		{"waiting without a reason", waitingFor(""), 0, SessionStatusWaiting, ""},
		{"waiting vault locked", waitingFor(vendorstore.WaitingVaultLocked), 0, SessionStatusWaiting, detailVaultLocked},
		{"waiting quota", waitingFor(vendorstore.WaitingQuota), 0, SessionStatusWaiting, "quota reached"},
		{"waiting capacity", waitingFor(vendorstore.WaitingCapacity), 0, SessionStatusWaiting, "at capacity"},
		{"unknown waiting reason kept as sent", waitingFor("new_reason"), 0, SessionStatusWaiting, "new_reason"},
		{"detached reads ready with its state", inState(vendorstore.StateDetached), 0, SessionStatusReady, vendorstore.StateDetached},
		{"closed has no stacked detail", inState(vendorstore.StateClosed), 0, SessionStatusReady, ""},
		{"background subagents keep it running", func(v *VendorSessionView) { v.BackgroundAgents = 2 }, 0, SessionStatusRunning, "2 in background"},
		{"no background subagents stays ready", func(v *VendorSessionView) { v.BackgroundAgents = 0 }, 0, SessionStatusReady, ""},
		{"waiting wins over background subagents", func(v *VendorSessionView) { waitingFor("")(v); v.BackgroundAgents = 1 }, 0, SessionStatusWaiting, ""},
		{"one pending request wins over running", inState(vendorstore.StateRunning), 1, SessionStatusNeedsApproval, "1 request"},
		{"two pending requests", inState(vendorstore.StateRunning), 2, SessionStatusNeedsApproval, twoRequests},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			v := sess("s", tt.mutate)
			gotStatus, gotDetail := sessionStatus(&v, tt.pending)
			if gotStatus != tt.wantStatus || gotDetail != tt.wantDetail {
				t.Fatalf("sessionStatus = (%q, %q), want (%q, %q)", gotStatus, gotDetail, tt.wantStatus, tt.wantDetail)
			}
		})
	}
}

func TestSessionStatusNeverFailed(t *testing.T) {
	t.Parallel()
	for _, state := range []string{
		vendorstore.StateReady, vendorstore.StateRunning, vendorstore.StateStarting, vendorstore.StateAwaitingApproval,
		vendorstore.StateWaiting, vendorstore.StateDetached, vendorstore.StateClosed, "unrecognized",
	} {
		v := sess("s", inState(state))
		if got, _ := sessionStatus(&v, 0); got == SessionStatusFailed {
			t.Fatalf("state %q reported failed, the host has no failed session state", state)
		}
	}
}

func TestClosedByRealError(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name      string
		reason    string
		resumable bool
		block     string
		want      bool
	}{
		{"vendor exit", closeVendor, true, "", true},
		{"actor_failure", "actor_failure", true, "", true},
		{"host_stop resumable", closeHost, true, "", false},
		{"user_request resumable", closeUser, true, "", false},
		{"empty reason resumable", "", true, "", false},
		{"cannot resume with a reason", closeHost, false, "no_handle", true},
		{"cannot resume without a reason", closeUser, false, "", false},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			v := sess("s", func(v *VendorSessionView) {
				v.CloseReason, v.Resumable, v.ResumeBlock = tt.reason, tt.resumable, tt.block
			})
			if got := closedByRealError(&v); got != tt.want {
				t.Fatalf("closedByRealError = %v, want %v", got, tt.want)
			}
		})
	}
}

func TestSessionDisplayTitle(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name   string
		mutate func(*VendorSessionView)
		want   string
	}{
		{"vendor title", func(v *VendorSessionView) { v.Title = "Bloom filter false positives" }, "Bloom filter false positives"},
		{"kept as plain text", func(v *VendorSessionView) { v.Title = "**bold** [link](http://x) <b>tag</b>" }, "**bold** [link](http://x) <b>tag</b>"},
		{"vendor and root", nil, "Claude · desktop"},
		{"codex", func(v *VendorSessionView) { v.Vendor, v.RootName = VendorCodex, "core" }, "Codex · core"},
		{"antigravity", func(v *VendorSessionView) { v.Vendor = VendorAGY }, "Antigravity · desktop"},
		{"no root", func(v *VendorSessionView) { v.RootName = "" }, "Claude"},
		{"no vendor, no root", func(v *VendorSessionView) { v.Vendor, v.RootName = "", "" }, "Session"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			v := sess("s", tt.mutate)
			if got := sessionDisplayTitle(&v); got != tt.want {
				t.Fatalf("title = %q, want %q", got, tt.want)
			}
		})
	}
}

func rowIDs(rows []SessionRow) []string {
	out := make([]string, 0, len(rows))
	for i := range rows {
		out = append(out, rows[i].SessionID)
	}
	return out
}

func TestBuildSessionRowsOrderAndPending(t *testing.T) {
	t.Parallel()
	views := []VendorSessionView{
		sess("oldest", func(v *VendorSessionView) { v.UpdatedAt = "2026-11-01T00:00:00Z" }),
		sess("none", func(v *VendorSessionView) { v.UpdatedAt = "" }),
		sess("newest", func(v *VendorSessionView) { v.UpdatedAt, v.State = "2026-12-02T00:00:00Z", vendorstore.StateRunning }),
		sess(midwayID, func(v *VendorSessionView) { v.UpdatedAt = "2026-11-20T00:00:00Z" }),
	}
	rows := buildSessionRows(views, map[string]int{midwayID: 2, "elsewhere": 1}, treeNow())
	if diff := cmp.Diff([]string{"newest", midwayID, "oldest", "none"}, rowIDs(rows)); diff != "" {
		t.Fatalf("order (-want +got):\n%s", diff)
	}
	if r := rows[1]; r.Status != SessionStatusNeedsApproval || r.PendingCount != 2 || r.StatusDetail != twoRequests {
		t.Fatalf("mid = %+v, want needs_approval with 2 pending", r)
	}
	if r := rows[0]; r.Status != SessionStatusRunning || r.PendingCount != 0 {
		t.Fatalf("new = %+v, want running", r)
	}
}

func TestBuildSessionRowsClosedMarks(t *testing.T) {
	t.Parallel()
	views := []VendorSessionView{
		sess("a", func(v *VendorSessionView) {
			v.State, v.CloseReason, v.UpdatedAt = vendorstore.StateClosed, closeVendor, "2026-12-03T00:00:00Z"
		}),
		sess("b", func(v *VendorSessionView) {
			v.State, v.CloseReason, v.Resumable, v.UpdatedAt = vendorstore.StateClosed, closeUser, true, "2026-12-02T00:00:00Z"
		}),
		sess("c", func(v *VendorSessionView) { v.CloseReason, v.UpdatedAt = closeVendor, "2026-12-01T00:00:00Z" }),
	}
	rows := buildSessionRows(views, nil, treeNow())
	type mark struct {
		Closed, ByError bool
		State           SessionRowState
	}
	got := make([]mark, 0, len(rows))
	for i := range rows {
		got = append(got, mark{rows[i].Closed, rows[i].ClosedByError, rows[i].RowState})
	}
	want := []mark{{true, true, SessionRowStateFailed}, {true, false, SessionRowStateClosed}, {false, false, SessionRowStateReady}}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("marks (-want +got):\n%s", diff)
	}
}

func TestStatusLine(t *testing.T) {
	t.Parallel()
	row := func(over func(*SessionRow)) SessionRow {
		r := SessionRow{Status: SessionStatusReady, UpdatedAt: ago(2 * time.Hour)}
		if over != nil {
			over(&r)
		}
		return r
	}
	tests := []struct {
		name string
		row  SessionRow
		want string
	}{
		{"ready with its idle age", row(nil), "ready · 2h"},
		{"closed with its age", row(func(r *SessionRow) { r.Closed, r.UpdatedAt = true, ago(72*time.Hour) }), "closed · 3d"},
		{"closed never stacks ready", row(func(r *SessionRow) { r.Closed, r.StatusDetail = true, string(SessionRowStateClosed) }), "closed · 2h"},
		{"running without an age", row(func(r *SessionRow) { r.Status = SessionStatusRunning }), string(SessionStatusRunning)},
		{"needs you with detail", row(func(r *SessionRow) { r.Status, r.StatusDetail = SessionStatusNeedsApproval, twoRequests }), "needs you · 2 requests"},
		{"ready with detail has no age", row(func(r *SessionRow) { r.StatusDetail = vendorstore.StateDetached }), "ready · detached"},
		{"waiting", row(func(r *SessionRow) { r.Status = SessionStatusWaiting }), "waiting"},
		{"unusable time drops the age", row(func(r *SessionRow) { r.UpdatedAt = "" }), string(SessionStatusReady)},
		{"closed with unusable time", row(func(r *SessionRow) { r.Closed, r.UpdatedAt = true, "" }), "closed"},
		{"just now", row(func(r *SessionRow) { r.UpdatedAt = ago(10 * time.Second) }), "ready · now"},
		{"minutes", row(func(r *SessionRow) { r.UpdatedAt = ago(5 * time.Minute) }), "ready · 5m"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			if got := statusLine(&tt.row, treeNow()); got != tt.want {
				t.Fatalf("statusLine = %q, want %q", got, tt.want)
			}
		})
	}
}

func TestFolderName(t *testing.T) {
	t.Parallel()
	tests := map[string]string{"/home/u/wt/": "wt", `C:\work\wt`: "wt", "": "", "/": ""}
	for in, want := range tests {
		if got := folderName(in); got != want {
			t.Errorf("folderName(%q) = %q, want %q", in, got, want)
		}
	}
}

func TestCombineStates(t *testing.T) {
	t.Parallel()
	const (
		ready   = SessionRowStateReady
		waiting = SessionRowStateWaiting
		running = SessionRowStateRunning
		failed  = SessionRowStateFailed
		needs   = SessionRowStateNeedsApproval
		closed  = SessionRowStateClosed
	)
	tests := []struct {
		in   []SessionRowState
		want SessionRowState
	}{
		{[]SessionRowState{ready, waiting, running}, running},
		{[]SessionRowState{ready, needs, failed}, needs},
		{[]SessionRowState{ready, waiting}, waiting},
		{[]SessionRowState{closed, ready}, ready},
		{[]SessionRowState{closed, closed}, closed},
		{[]SessionRowState{running, failed}, failed},
		{nil, closed},
	}
	for _, tt := range tests {
		if got := combineStates(tt.in); got != tt.want {
			t.Errorf("combineStates(%v) = %q, want %q", tt.in, got, tt.want)
		}
	}
}

// treeRows builds rows from views in the given order (the tests pass them newest first).
func treeRows(views ...VendorSessionView) []SessionRow {
	rows := make([]SessionRow, 0, len(views))
	for i := range views {
		rows = append(rows, buildSessionRows(views[i:i+1], nil, treeNow())...)
	}
	return rows
}

func onBranch(branch string, rest ...func(*VendorSessionView)) func(*VendorSessionView) {
	return func(v *VendorSessionView) {
		v.Branch = branch
		for _, f := range rest {
			f(v)
		}
	}
}

func team(lead, role string) func(*VendorSessionView) {
	return func(v *VendorSessionView) { v.TeamID, v.LeadSessionID, v.RoleName = "t1", lead, role }
}

func nodeKeys(nodes []SessionTreeNode) []string {
	out := make([]string, 0, len(nodes))
	for i := range nodes {
		out = append(out, nodes[i].Key)
		out = append(out, nodeKeys(nodes[i].Children)...)
	}
	return out
}

type shape struct {
	Kind  SessionTreeNodeKind
	Level int
	ID    string
}

func shapes(nodes []SessionTreeNode) []shape {
	out := make([]shape, 0, len(nodes))
	for i := range nodes {
		id := nodes[i].Branch
		if nodes[i].Session != nil {
			id = nodes[i].Session.SessionID
		}
		out = append(out, shape{nodes[i].Kind, nodes[i].Level, id})
	}
	return out
}

func TestTreeGroupsByBranch(t *testing.T) {
	t.Parallel()
	tree := buildSessionTree(treeRows(
		sess("a", onBranch(branchMain)), sess("b", onBranch("feature/x")), sess("c", onBranch(branchMain)),
	))
	want := []shape{{SessionNodeBranch, 1, branchMain}, {SessionNodeBranch, 1, "feature/x"}}
	if diff := cmp.Diff(want, shapes(tree)); diff != "" {
		t.Fatalf("branches (-want +got):\n%s", diff)
	}
	if tree[0].SessionCount != 2 || tree[1].SessionCount != 1 {
		t.Fatalf("session counts = %d, %d, want 2, 1", tree[0].SessionCount, tree[1].SessionCount)
	}
	if diff := cmp.Diff([]shape{{SessionNodeSession, 2, "a"}, {SessionNodeSession, 2, "c"}}, shapes(tree[0].Children)); diff != "" {
		t.Fatalf("main children (-want +got):\n%s", diff)
	}
}

func TestTreeWorktreeKeepsBranchApart(t *testing.T) {
	t.Parallel()
	tree := buildSessionTree(treeRows(
		sess("a", onBranch(branchMain)),
		sess("b", onBranch(branchMain, func(v *VendorSessionView) { v.WorktreePath = "/home/u/work/fugue-fug230/" })),
	))
	if len(tree) != 2 {
		t.Fatalf("got %d branch rows, want 2", len(tree))
	}
	if tree[0].WorktreeFolder != "" || tree[1].WorktreeFolder != "fugue-fug230" {
		t.Fatalf("worktree folders = %q, %q", tree[0].WorktreeFolder, tree[1].WorktreeFolder)
	}
	if tree[0].Key == tree[1].Key {
		t.Fatalf("both branch rows share key %q", tree[0].Key)
	}
}

func TestTreeSessionsWithoutBranchComeLastFlat(t *testing.T) {
	t.Parallel()
	tree := buildSessionTree(treeRows(sess("old1", nil), sess("a", onBranch(branchMain)), sess("old2", nil)))
	want := []shape{{SessionNodeBranch, 1, branchMain}, {SessionNodeSession, 1, "old1"}, {SessionNodeSession, 1, "old2"}}
	if diff := cmp.Diff(want, shapes(tree)); diff != "" {
		t.Fatalf("tree (-want +got):\n%s", diff)
	}
}

func TestTreeEmptyWorkspaceHasNoRows(t *testing.T) {
	t.Parallel()
	if tree := buildSessionTree(nil); len(tree) != 0 {
		t.Fatalf("tree = %+v, want none", tree)
	}
}

func teamViews() []VendorSessionView {
	return []VendorSessionView{
		sess(idLead, onBranch(branchMain, team(idLead, idLead), inState(vendorstore.StateWaiting))),
		sess("m-b", onBranch("fugue/task/b", team(idLead, "backend"), inState(vendorstore.StateRunning))),
		sess("m-a", onBranch("fugue/task/a", team(idLead, "architect"))),
		sess("m-c", onBranch("fugue/task/c", team(idLead, "tester"), func(v *VendorSessionView) {
			v.State, v.CloseReason = vendorstore.StateClosed, closeVendor
		})),
		sess(idLone, onBranch(branchMain)),
	}
}

func TestTreeTeamUnderItsLead(t *testing.T) {
	t.Parallel()
	tree := buildSessionTree(treeRows(teamViews()...))
	if len(tree) != 1 {
		t.Fatalf("got %d top rows, want one branch", len(tree))
	}
	branch := tree[0]
	if branch.SessionCount != 5 {
		t.Fatalf("branch session count = %d, want 5", branch.SessionCount)
	}
	if diff := cmp.Diff([]shape{{SessionNodeLead, 2, idLead}, {SessionNodeSession, 2, idLone}}, shapes(branch.Children)); diff != "" {
		t.Fatalf("branch children (-want +got):\n%s", diff)
	}
	lead := branch.Children[0]
	if lead.MemberCount != 3 {
		t.Fatalf("member count = %d, want 3", lead.MemberCount)
	}
	want := []shape{{SessionNodeMember, 3, "m-a"}, {SessionNodeMember, 3, "m-b"}, {SessionNodeMember, 3, "m-c"}}
	if diff := cmp.Diff(want, shapes(lead.Children)); diff != "" {
		t.Fatalf("members by role (-want +got):\n%s", diff)
	}
	if lead.Combined != SessionRowStateFailed {
		t.Fatalf("team state = %q, want failed (a member closed by error; running and waiting rank below)", lead.Combined)
	}
}

func TestTreeMemberOrderIsRoleThenID(t *testing.T) {
	t.Parallel()
	tree := buildSessionTree(treeRows(
		sess(idLead, team(idLead, idLead)),
		sess("z", team(idLead, "Backend")),
		sess("b", team(idLead, "backend")),
		sess("a", team(idLead, "backend")),
	))
	got := make([]string, 0, len(tree[0].Children))
	for i := range tree[0].Children {
		got = append(got, tree[0].Children[i].Session.SessionID)
	}
	// Roles compare without case; equal roles fall back to the id.
	if diff := cmp.Diff([]string{"z", "a", "b"}, got); diff != "" {
		t.Fatalf("members (-want +got):\n%s", diff)
	}
}

func TestTreeMemberWhoseLeadIsGoneIsLone(t *testing.T) {
	t.Parallel()
	tree := buildSessionTree(treeRows(sess("m", onBranch("fugue/task/m", team("gone", "backend")))))
	if diff := cmp.Diff([]shape{{SessionNodeBranch, 1, "fugue/task/m"}}, shapes(tree)); diff != "" {
		t.Fatalf("tree (-want +got):\n%s", diff)
	}
	if diff := cmp.Diff([]shape{{SessionNodeSession, 2, "m"}}, shapes(tree[0].Children)); diff != "" {
		t.Fatalf("children (-want +got):\n%s", diff)
	}
}

func TestTreeLeadWithoutMembersIsLone(t *testing.T) {
	t.Parallel()
	tree := buildSessionTree(treeRows(sess(idLead, onBranch(branchMain, team(idLead, "")))))
	if tree[0].Children[0].Kind != SessionNodeSession {
		t.Fatalf("kind = %q, want session", tree[0].Children[0].Kind)
	}
}

func TestTreeDoesNotNestUnderAMember(t *testing.T) {
	t.Parallel()
	tree := buildSessionTree(treeRows(sess(idLead, team(idLead, "")), sess(midwayID, team(idLead, "")), sess("deep", team(midwayID, ""))))
	if diff := cmp.Diff([]shape{{SessionNodeLead, 1, idLead}, {SessionNodeSession, 1, "deep"}}, shapes(tree)); diff != "" {
		t.Fatalf("tree (-want +got):\n%s", diff)
	}
	if diff := cmp.Diff([]shape{{SessionNodeMember, 2, midwayID}}, shapes(tree[0].Children)); diff != "" {
		t.Fatalf("members (-want +got):\n%s", diff)
	}
}

func TestTreeTeamWithoutBranchSitsAtTop(t *testing.T) {
	t.Parallel()
	tree := buildSessionTree(treeRows(sess(idLead, team(idLead, "")), sess("m", team(idLead, "r"))))
	if diff := cmp.Diff([]shape{{SessionNodeLead, 1, idLead}}, shapes(tree)); diff != "" {
		t.Fatalf("tree (-want +got):\n%s", diff)
	}
	if tree[0].Children[0].Level != 2 {
		t.Fatalf("member level = %d, want 2", tree[0].Children[0].Level)
	}
}

func TestTreeKeysAreUnique(t *testing.T) {
	t.Parallel()
	tree := buildSessionTree(treeRows(
		sess("a", onBranch("m")), sess("b", onBranch("m")),
		sess("c", onBranch("n", team("c", ""))), sess("d", onBranch("n", team("c", ""))),
	))
	keys := nodeKeys(tree)
	seen := map[string]bool{}
	for _, k := range keys {
		if seen[k] {
			t.Fatalf("duplicate key %q in %v", k, keys)
		}
		seen[k] = true
	}
}

func closedView(id string, over func(*VendorSessionView)) VendorSessionView {
	return sess(id, func(v *VendorSessionView) {
		v.State, v.CloseReason, v.Resumable, v.UpdatedAt = vendorstore.StateClosed, closeUser, true, ago(72*time.Hour)
		if over != nil {
			over(v)
		}
	})
}

func foldRows() []SessionRow {
	views := make([]VendorSessionView, 0, 28)
	views = append(views, sess("o1", nil), sess("o2", inState(vendorstore.StateRunning)), sess("o3", nil))
	for i := range 25 {
		views = append(views, closedView("c"+string(rune('a'+i)), nil))
	}
	return treeRows(views...)
}

// topIDs are the session ids of the open tree, in screen order.
func topIDs(v *SessionTreeView) []string {
	keys := nodeKeys(v.Open)
	out := make([]string, 0, len(keys))
	for _, k := range keys {
		out = append(out, k[2:])
	}
	return out
}

func foldQuery() *SessionTreeQuery { return &SessionTreeQuery{WorkspaceID: treeWorkspace} }

func TestSessionTreeViewFoldCollapsed(t *testing.T) {
	t.Parallel()
	v := buildSessionTreeView(foldRows(), foldQuery())
	if diff := cmp.Diff([]string{"o1", "o2", "o3"}, topIDs(&v)); diff != "" {
		t.Fatalf("open (-want +got):\n%s", diff)
	}
	if len(v.Closed) != 0 || v.ClosedCount != 25 || v.ClosedRemaining != 0 {
		t.Fatalf("fold = %d shown, count %d, remaining %d", len(v.Closed), v.ClosedCount, v.ClosedRemaining)
	}
}

func TestSessionTreeViewFoldPagesTenAtATime(t *testing.T) {
	t.Parallel()
	rows := foldRows()
	for _, tt := range []struct{ pages, shown, remaining int }{{0, 10, 15}, {1, 10, 15}, {2, 20, 5}, {3, 25, 0}, {9, 25, 0}} {
		q := foldQuery()
		q.ClosedExpanded, q.ClosedPages = true, tt.pages
		v := buildSessionTreeView(rows, q)
		if len(v.Closed) != tt.shown || v.ClosedRemaining != tt.remaining {
			t.Fatalf("pages %d: shown %d remaining %d, want %d and %d", tt.pages, len(v.Closed), v.ClosedRemaining, tt.shown, tt.remaining)
		}
	}
	q := foldQuery()
	q.ClosedExpanded = true
	first := buildSessionTreeView(rows, q)
	if first.Closed[0].SessionID != "ca" || first.Closed[9].SessionID != "cj" {
		t.Fatalf("first page = %s..%s, want ca..cj", first.Closed[0].SessionID, first.Closed[9].SessionID)
	}
}

func TestSessionTreeViewNoFoldWhenNothingIsClosed(t *testing.T) {
	t.Parallel()
	if v := buildSessionTreeView(treeRows(sess("a", nil)), foldQuery()); v.ClosedCount != 0 {
		t.Fatalf("closed count = %d, want 0", v.ClosedCount)
	}
}

func TestSessionTreeViewFailedCloseStaysUntilOpenedOnce(t *testing.T) {
	t.Parallel()
	failed := closedView("f", func(v *VendorSessionView) { v.CloseReason = closeVendor })
	rows := treeRows(failed, closedView("q", nil))
	before := buildSessionTreeView(rows, foldQuery())
	if diff := cmp.Diff([]string{"f"}, topIDs(&before)); diff != "" {
		t.Fatalf("before open (-want +got):\n%s", diff)
	}
	q := foldQuery()
	q.Seen = []string{"f"}
	after := buildSessionTreeView(rows, q)
	if len(after.Open) != 0 || after.ClosedCount != 2 {
		t.Fatalf("after open: %d open rows, fold %d, want 0 and 2", len(after.Open), after.ClosedCount)
	}
}

func TestSessionTreeViewPinnedClosedSessionStaysOpen(t *testing.T) {
	t.Parallel()
	q := foldQuery()
	q.Pinned = []string{"b"}
	v := buildSessionTreeView(treeRows(closedView("a", nil), closedView("b", nil)), q)
	if diff := cmp.Diff([]string{"b"}, topIDs(&v)); diff != "" || v.ClosedCount != 1 {
		t.Fatalf("open (-want +got):\n%s\nfold %d, want 1", diff, v.ClosedCount)
	}
}

func TestSessionTreeViewFilteringListsEverySessionWithNoFold(t *testing.T) {
	t.Parallel()
	q := foldQuery()
	q.Filtering = true
	v := buildSessionTreeView(foldRows(), q)
	if len(v.Open) != 28 || v.ClosedCount != 0 {
		t.Fatalf("open %d, fold %d, want 28 and 0", len(v.Open), v.ClosedCount)
	}
}

func TestSessionTreeViewClosedLeadStaysWhileAMemberIsOpen(t *testing.T) {
	t.Parallel()
	rows := treeRows(
		sess("m", team(idLead, "")),
		closedView(idLead, func(v *VendorSessionView) { v.LeadSessionID = idLead }),
		closedView("stray", nil),
	)
	v := buildSessionTreeView(rows, foldQuery())
	if diff := cmp.Diff([]string{idLead, "m"}, topIDs(&v)); diff != "" {
		t.Fatalf("open (-want +got):\n%s", diff)
	}
	if v.ClosedCount != 1 {
		t.Fatalf("fold = %d, want 1", v.ClosedCount)
	}
}

func TestSessionTreeViewListsOnlyTheAskedWorkspace(t *testing.T) {
	t.Parallel()
	rows := treeRows(sess("a", nil), sess("b", func(v *VendorSessionView) { v.WorkspaceID = "ws2" }))
	v := buildSessionTreeView(rows, &SessionTreeQuery{WorkspaceID: "ws2"})
	if diff := cmp.Diff([]string{"b"}, topIDs(&v)); diff != "" {
		t.Fatalf("open (-want +got):\n%s", diff)
	}
}

func TestSessionTreeQueryKeepsTheLeadOfAMatch(t *testing.T) {
	t.Parallel()
	rows := treeRows(
		sess(idLead, team(idLead, idLead)),
		sess(idOne, team(idLead, "backend")),
		sess(idTwo, team(idLead, "tester")),
		sess(idLone, func(v *VendorSessionView) { v.Title = "Fix login" }),
	)
	all := []string{keyLead, keyOne, keyTwo, keyLone}
	tests := []struct {
		query string
		want  []string
	}{
		{"", all},
		{"  BACKEND ", []string{keyLead, keyOne}},
		{"fix", []string{keyLone}},
		{treeSonnet, all},
		{"ready", all},
		{"nothing matches", []string{}},
	}
	for _, tt := range tests {
		t.Run(tt.query, func(t *testing.T) {
			t.Parallel()
			v := buildSessionTreeView(rows, &SessionTreeQuery{WorkspaceID: treeWorkspace, Query: tt.query, Filtering: true})
			if diff := cmp.Diff(tt.want, nodeKeys(v.Open)); diff != "" {
				t.Fatalf("keys (-want +got):\n%s", diff)
			}
		})
	}
}

func TestPendingBySession(t *testing.T) {
	t.Parallel()
	req := func(session string) PendingInteractionView { return PendingInteractionView{SessionID: session} }
	tests := []struct {
		name string
		in   []PendingInteractionView
		want map[string]int
	}{
		{"none", nil, map[string]int{}},
		{"one session one request", []PendingInteractionView{req("a")}, map[string]int{"a": 1}},
		{"counts per session", []PendingInteractionView{req("a"), req("b"), req("a")}, map[string]int{"a": 2, "b": 1}},
		{"a request of no session is counted under the empty id", []PendingInteractionView{req("")}, map[string]int{"": 1}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			if diff := cmp.Diff(tt.want, pendingBySession(tt.in)); diff != "" {
				t.Fatalf("pendingBySession (-want +got):\n%s", diff)
			}
		})
	}
}
