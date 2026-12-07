package app

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/gitops"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	finalFileA   = "fa.txt"
	finalFileB   = "fb.txt"
	finalMemberA = "fr-ma"
	finalMemberB = "fr-mb"
)

// multiRepoFinalFixture is an integration team over a workspace root that is a
// folder of two repositories (FUG-218): member fr-ma works in repo-a and fr-mb
// in repo-b, each with its own team branch and worktree.
type multiRepoFinalFixture struct {
	*integrationFixture
	dirs  map[string]string
	bases map[string]string
}

func newMultiRepoFinalFixture(t *testing.T, teamID string) *multiRepoFinalFixture {
	t.Helper()
	f := newTeamFixture(t, "", false)
	canonRoot, err := filepath.EvalSymlinks(f.root)
	if err != nil {
		t.Fatal(err)
	}
	ctx := t.Context()
	gm := f.rt.teamTasks.git
	teamBr, err := gitops.TeamBranchName(teamID)
	if err != nil {
		t.Fatal(err)
	}
	dirs, bases := map[string]string{}, map[string]string{}
	for _, name := range []string{repoAName, repoBName} {
		initRepo(t, filepath.Join(f.root, name))
		dirs[name] = filepath.Join(canonRoot, name)
		head, headErr := gm.WorktreeHead(ctx, dirs[name])
		if headErr != nil {
			t.Fatal(headErr)
		}
		bases[name] = head
		if brErr := gm.CreateTeamBranch(ctx, dirs[name], teamID, head); brErr != nil {
			t.Fatal(brErr)
		}
	}
	leadSess := "sess-" + teamID + "-lead"
	tasks := make([]vendorstore.NewTaskInput, 1, 3)
	tasks[0] = vendorstore.NewTaskInput{
		TaskID: intLeadTaskID, HierarchyRole: vendorstore.RoleLead, CatalogRole: gateTestRoleCoder,
		Deliverable: vendorstore.DeliverableReport, CreatedEventID: intLeadCreated,
		ProtectedSpec: mustMarshalJSON(t, teams.ProtectedTaskContent{Goal: intLeadGoal}),
	}
	sessions := make([][3]string, 1, 3)
	sessions[0] = [3]string{leadSess, intLeadTaskID, string(vendorstore.RoleLead)}
	for id, repo := range map[string]string{finalMemberA: repoAName, finalMemberB: repoBName} {
		tasks = append(tasks, vendorstore.NewTaskInput{
			TaskID: id, ParentTaskID: intLeadTaskID, HierarchyRole: vendorstore.RoleMember,
			CatalogRole: gateTestRoleCoder, Deliverable: vendorstore.DeliverableDiff, CreatedEventID: "c-" + id,
			ProtectedSpec: mustMarshalJSON(t, teams.ProtectedTaskContent{Goal: id, WriteScope: []string{"*"}, Repo: repo}),
		})
		sessions = append(sessions, [3]string{"sess-" + id, id, string(vendorstore.RoleMember)})
	}
	seedIntegrationStore(t, f, &integrationTeamSpec{teamID: teamID, leadSess: leadSess, tasks: tasks, sessions: sessions})
	fx := &integrationFixture{
		teamProposalFixture: f, teamID: teamID, leadSess: leadSess, repoDir: canonRoot,
		repoID: repoIDFor(canonRoot), teamBr: teamBr,
	}
	return &multiRepoFinalFixture{integrationFixture: fx, dirs: dirs, bases: bases}
}

// work commits one file in a task worktree of the repository.
func (m *multiRepoFinalFixture) work(t *testing.T, taskID, repo, file, content string) {
	t.Helper()
	wt, err := m.rt.teamTasks.git.CreateTaskWorktree(t.Context(), m.rt.teamTasks.dataDir, m.dirs[repo], repoIDFor(m.dirs[repo]), gitTaskID(taskID), m.teamBr)
	if err != nil {
		t.Fatalf("CreateTaskWorktree(%s): %v", taskID, err)
	}
	m.writeAndCommit(t, wt, file, content)
}

func (m *multiRepoFinalFixture) runBothMembers(t *testing.T) {
	t.Helper()
	m.work(t, finalMemberA, repoAName, finalFileA, "from a\n")
	m.work(t, finalMemberB, repoBName, finalFileB, "from b\n")
	m.doneAndAccept(t, finalMemberA, finalMemberB)
	m.waitMergeIdle(t)
}

func (m *multiRepoFinalFixture) mainHead(t *testing.T, repo string) string {
	t.Helper()
	head, err := m.rt.teamTasks.git.BranchHead(t.Context(), m.dirs[repo], "main")
	if err != nil {
		t.Fatal(err)
	}
	return head
}

// TestFinalReviewMergesEachRepositoryOfAMultiRepoTeam: the card covers both
// repositories by name, approval merges each repository's team branch into its
// own main, and the team is done only after both merged.
func TestFinalReviewMergesEachRepositoryOfAMultiRepoTeam(t *testing.T) {
	t.Parallel()
	m := newMultiRepoFinalFixture(t, "team-fr-multi")
	m.runBothMembers(t)

	rec, _, err := m.hp.vendorStore.TeamSnapshot(t.Context(), m.teamID)
	if err != nil || rec.State != vendorstore.TeamStateFinalReview {
		t.Fatalf("team state = (%s, %v), want final_review", rec.State, err)
	}
	card := findPendingFinalReviewCard(t, m.integrationFixture)
	for _, want := range []string{repoAName, repoBName, finalFileA, finalFileB} {
		if !strings.Contains(card.Body, want) {
			t.Fatalf("final review card lacks %q:\n%s", want, card.Body)
		}
	}
	if strings.Contains(card.Body, m.repoDir) {
		t.Fatalf("card carries an absolute path:\n%s", card.Body)
	}
	answerFinalReviewCard(t, m.integrationFixture, &card, decisionApprove, "")
	m.waitMergeIdle(t)

	rec, _, err = m.hp.vendorStore.TeamSnapshot(t.Context(), m.teamID)
	if err != nil || rec.State != vendorstore.TeamStateDone {
		t.Fatalf("team state after approve = (%s, %v), want done", rec.State, err)
	}
	for _, repo := range []string{repoAName, repoBName} {
		if got := m.mainHead(t, repo); got == m.bases[repo] {
			t.Fatalf("%s main did not advance", repo)
		}
	}
	for repo, file := range map[string]string{repoAName: finalFileA, repoBName: finalFileB} {
		if _, statErr := os.Stat(filepath.Join(m.dirs[repo], file)); statErr != nil {
			t.Fatalf("%s lacks %s after the merge: %v", repo, file, statErr)
		}
	}
}

// TestFinalMergeConflictInOneRepositoryReturnsToTheLead: a conflict in one
// repository ends the way a single-repository conflict does: its main is
// untouched, the team returns to active and the lead's reason names the
// repository and the file, with no path.
func TestFinalMergeConflictInOneRepositoryReturnsToTheLead(t *testing.T) {
	t.Parallel()
	m := newMultiRepoFinalFixture(t, "team-fr-multi-conflict")
	m.work(t, finalMemberA, repoAName, finalFileA, "from a\n")
	m.work(t, finalMemberB, repoBName, "shared.txt", "team version\n")
	m.doneAndAccept(t, finalMemberA, finalMemberB)
	m.waitMergeIdle(t)

	if err := os.WriteFile(filepath.Join(m.dirs[repoBName], "shared.txt"), []byte("main version\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := m.rt.teamTasks.git.CommitWorktree(t.Context(), m.dirs[repoBName], "conflicting main commit"); err != nil {
		t.Fatal(err)
	}
	before := m.mainHead(t, repoBName)
	card := findPendingFinalReviewCard(t, m.integrationFixture)
	answerFinalReviewCard(t, m.integrationFixture, &card, decisionApprove, "")
	m.waitMergeIdle(t)

	if after := m.mainHead(t, repoBName); after != before {
		t.Fatalf("%s main changed on conflict", repoBName)
	}
	rec, _, err := m.hp.vendorStore.TeamSnapshot(t.Context(), m.teamID)
	if err != nil || rec.State != vendorstore.TeamStateActive {
		t.Fatalf("team state on conflict = (%s, %v), want active", rec.State, err)
	}
	assertConflictRecordedForLead(t, m.integrationFixture, "shared.txt")
	assertConflictRecordedForLead(t, m.integrationFixture, repoBName)
	if m.hasPathInRevision(t) {
		t.Fatal("the revision reason carries an absolute path")
	}
}

func (m *multiRepoFinalFixture) hasPathInRevision(t *testing.T) bool {
	t.Helper()
	events, err := m.hp.vendorStore.TeamEventsSince(t.Context(), m.teamID, 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	for i := range events {
		if events[i].EventType != vendorstore.EventTeamDecided || events[i].Outcome != "revision" {
			continue
		}
		payload, openErr := m.hp.vendorStore.OpenTeamEventPayload(t.Context(), m.teamID, events[i].Sequence)
		if openErr != nil {
			t.Fatal(openErr)
		}
		if strings.Contains(string(payload), m.repoDir) {
			return true
		}
	}
	return false
}
