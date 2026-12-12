package app

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
)

const (
	pickedAgentID = "added-1"
	unknownTaskID = "no-such-task"
	escapeLink    = "escape"
	outsideDir    = "outside"
)

// addedAgent is the task the card's "Add agent" form sends: a member under the
// lead, with the repository the owner picked.
func addedAgent(repo string) teams.ProposedTask {
	return teams.ProposedTask{
		ID: pickedAgentID, ParentTaskID: teamTestLeadTask, TeamRole: teams.RoleMember, Role: teamTestRole,
		Goal: "Check the picked repository", WriteScope: []string{}, Deliverable: teams.DeliverableReport, Repo: repo,
	}
}

func editJSON(t *testing.T, edit *teams.EditSet) string {
	t.Helper()
	edit.Version = teams.EditSetVersion
	raw, err := json.Marshal(edit)
	if err != nil {
		t.Fatal(err)
	}
	return string(raw)
}

// proposeMultiRepo proposes reposArgs under the multi-repository root and
// shares the git manager with the read model, as the host does.
func (f *multiRepoFixture) proposeMultiRepo(t *testing.T) string {
	t.Helper()
	f.rt.tasksService.SetWorktreePruner(f.rt.workspaces.domain, f.disp.deps.Git, f.dataDir)
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, reposArgs())
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	return teamID
}

// TestProposedTeamViewListsRepositoriesByName pins the list exposure: a root
// that is not a repository yields its repositories as names only, without the
// plain directory, the escaping symlink or any path.
func TestProposedTeamViewListsRepositoriesByName(t *testing.T) {
	t.Parallel()
	f := newMultiRepoFixture(t)
	teamID := f.proposeMultiRepo(t)
	view, err := f.rt.tasksService.GetTeam(t.Context(), teamID, "")
	if err != nil {
		t.Fatalf("GetTeam: %v", err)
	}
	if !view.RepoRequired {
		t.Fatal("RepoRequired = false, want true for a root that is not a repository")
	}
	if want := []string{repoAName, repoBName}; !slices.Equal(view.Repos, want) {
		t.Fatalf("Repos = %v, want %v", view.Repos, want)
	}
	for _, name := range view.Repos {
		if strings.ContainsAny(name, `/\`) || strings.Contains(name, f.canonRoot) {
			t.Errorf("repo name %q looks like a path", name)
		}
	}
}

// TestRootRepositoryShowsNoPicker: a root that is itself a work tree needs no
// picker, so the view carries neither the flag nor names.
func TestRootRepositoryShowsNoPicker(t *testing.T) {
	t.Parallel()
	f := newDispatchFixture(t, true)
	f.rt.tasksService.SetWorktreePruner(f.rt.workspaces.domain, f.disp.deps.Git, f.dataDir)
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, validTeamProposalArgs())
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	view, err := f.rt.tasksService.GetTeam(t.Context(), teamID, "")
	if err != nil {
		t.Fatalf("GetTeam: %v", err)
	}
	if view.RepoRequired || len(view.Repos) != 0 {
		t.Fatalf("RepoRequired = %v, Repos = %v, want neither", view.RepoRequired, view.Repos)
	}
}

// TestAddedAgentWithPickedRepoStartsOnThatRepository pins the acceptance: an
// agent added on the card with a repository starts in a worktree of it.
func TestAddedAgentWithPickedRepoStartsOnThatRepository(t *testing.T) {
	t.Parallel()
	f := newMultiRepoFixture(t)
	edit := editJSON(t, &teams.EditSet{AddTasks: []teams.ProposedTask{addedAgent(repoBName)}})
	teamID := f.approve(t, reposArgs(), decisionApproveEdited, edit)
	if err := f.disp.Dispatch(t.Context(), teamID); err != nil {
		t.Fatalf("Dispatch: %v", err)
	}
	canon, err := filepath.EvalSymlinks(filepath.Join(f.root, repoBName))
	if err != nil {
		t.Fatal(err)
	}
	id := teamID + "." + pickedAgentID
	req, ok := f.sessions.startFor(id)
	if want := filepath.Join(f.dataDir, "worktrees", repoIDFor(canon), id); !ok || req.Cwd != want {
		t.Fatalf("added agent cwd = %q (started %v), want %q", req.Cwd, ok, want)
	}
}

// TestAddedAgentWithoutRepoIsRefusedByTheHost: the card blocks this case, and
// the host still refuses it (the lead has no repository to inherit), leaving
// the card answerable.
func TestAddedAgentWithoutRepoIsRefusedByTheHost(t *testing.T) {
	t.Parallel()
	f := newMultiRepoFixture(t)
	if _, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, reposArgs()); err != nil {
		t.Fatalf("Propose: %v", err)
	}
	edit := editJSON(t, &teams.EditSet{AddTasks: []teams.ProposedTask{addedAgent("")}})
	err := f.answerCard(t, "no-pick", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, edit)
	if errcode.CodeOf(err) != errcode.InvalidArgument || !strings.Contains(err.Error(), repoAName) {
		t.Fatalf("answer = %v, want invalid_argument listing the repositories", err)
	}
	picked := editJSON(t, &teams.EditSet{AddTasks: []teams.ProposedTask{addedAgent(repoAName)}})
	if err := f.answerCard(t, "with-pick", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, picked); err != nil {
		t.Fatalf("answer with a pick after a refusal: %v", err)
	}
}

// TestTaskRepoEditMovesAnExistingTask: the repository of a proposed task can be
// changed on the card; the sealed spec carries it and the task starts there.
func TestTaskRepoEditMovesAnExistingTask(t *testing.T) {
	t.Parallel()
	f := newMultiRepoFixture(t)
	edit := editJSON(t, &teams.EditSet{TaskRepos: []teams.TaskRepoEdit{{TaskID: teamTestTaskA, Repo: repoBName}}})
	teamID := f.approve(t, reposArgs(), decisionApproveEdited, edit)
	repo, err := taskRepoName(t.Context(), f.hp.vendorStore, teamID, teamID+"."+teamTestTaskA)
	if err != nil || repo != repoBName {
		t.Fatalf("sealed repo = %q (%v), want %q", repo, err, repoBName)
	}
	if dispatchErr := f.disp.Dispatch(t.Context(), teamID); dispatchErr != nil {
		t.Fatalf("Dispatch: %v", dispatchErr)
	}
	canon, err := filepath.EvalSymlinks(filepath.Join(f.root, repoBName))
	if err != nil {
		t.Fatal(err)
	}
	id := teamID + "." + teamTestTaskA
	req, ok := f.sessions.startFor(id)
	if want := filepath.Join(f.dataDir, "worktrees", repoIDFor(canon), id); !ok || req.Cwd != want {
		t.Fatalf("task cwd = %q (started %v), want %q", req.Cwd, ok, want)
	}
}

// TestRepoPickOutsideTheDiscoveredNamesIsRefused: the client's name is mapped
// back to a repository the host found, never joined into a path. Traversal,
// nested, absolute, symlink-escaping, non-repository and empty names are all
// refused with a typed error that carries no path, and the card stays
// answerable.
func TestRepoPickOutsideTheDiscoveredNamesIsRefused(t *testing.T) {
	t.Parallel()
	f := newMultiRepoFixture(t)
	if _, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, reposArgs()); err != nil {
		t.Fatalf("Propose: %v", err)
	}
	names := map[string]string{
		"parent segment": "..",
		"parent repo":    "../" + repoAName,
		"nested":         repoAName + "/sub",
		"slash":          "a/b",
		"absolute path":  f.canonRoot + "/" + repoAName,
		"root absolute":  "/",
		"link out":       escapeLink,
		"plain":          plainDirName,
		"absent":         missingDir,
		"git dir":        ".git",
		"backslash":      `..\` + repoAName,
		"case":           strings.ToUpper(repoAName),
		"empty":          "",
	}
	for label, name := range names {
		asEdit := editJSON(t, &teams.EditSet{TaskRepos: []teams.TaskRepoEdit{{TaskID: teamTestTaskA, Repo: name}}})
		assertPickRefused(t, f, label+" edit", asEdit)
		if name == "" {
			continue
		}
		asAdd := editJSON(t, &teams.EditSet{AddTasks: []teams.ProposedTask{addedAgent(name)}})
		assertPickRefused(t, f, label+" add", asAdd)
	}
	valid := editJSON(t, &teams.EditSet{TaskRepos: []teams.TaskRepoEdit{{TaskID: teamTestTaskA, Repo: repoBName}}})
	if err := f.answerCard(t, "valid-after-refusals", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, valid); err != nil {
		t.Fatalf("a valid pick after the refusals: %v", err)
	}
}

func assertPickRefused(t *testing.T, f *multiRepoFixture, label, edit string) {
	t.Helper()
	err := f.answerCard(t, "refuse-"+strings.ReplaceAll(label, " ", "-"), teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, edit)
	if errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Errorf("%s: answer = %v, want invalid_argument", label, err)
		return
	}
	if strings.Contains(err.Error(), f.canonRoot) || strings.Contains(err.Error(), f.root) {
		t.Errorf("%s: error %q carries an absolute path", label, err)
	}
}

// TestRepoEditNamingAnUnknownTaskIsRefused: a repository edit for a task the
// plan does not have is a typed refusal, not a silent no-op.
func TestRepoEditNamingAnUnknownTaskIsRefused(t *testing.T) {
	t.Parallel()
	f := newMultiRepoFixture(t)
	if _, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, reposArgs()); err != nil {
		t.Fatalf("Propose: %v", err)
	}
	edit := editJSON(t, &teams.EditSet{TaskRepos: []teams.TaskRepoEdit{{TaskID: unknownTaskID, Repo: repoAName}}})
	err := f.answerCard(t, "ghost-task", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, edit)
	if errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("answer = %v, want invalid_argument", err)
	}
}

// TestRepoPickNeedsGit: without a git manager the host cannot discover
// repositories, so a pick fails closed instead of being trusted.
func TestRepoPickNeedsGit(t *testing.T) {
	t.Parallel()
	f := newDispatchFixture(t, true)
	if _, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, validTeamProposalArgs()); err != nil {
		t.Fatalf("Propose: %v", err)
	}
	edit := editJSON(t, &teams.EditSet{TaskRepos: []teams.TaskRepoEdit{{TaskID: teamTestTaskA, Repo: repoAName}}})
	err := f.answerCard(t, "no-git", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, edit)
	if errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("answer = %v, want failed_precondition", err)
	}
}

// addRepos makes n more repositories under the fixture's root, named
// repo-000, repo-001 and so on; they sort before repo-a and repo-b.
func (f *multiRepoFixture) addRepos(t *testing.T, n int) []string {
	t.Helper()
	names := make([]string, 0, n)
	for i := range n {
		name := fmt.Sprintf("repo-%03d", i)
		initRepo(t, filepath.Join(f.root, name))
		names = append(names, name)
	}
	return names
}

// TestRepositoryBeyondTheLeadListCapIsListedAndPickable pins the card's own
// bound: with more repositories than the lead's error lists, the card still
// offers them all, and a pick of the last one approves and starts there. The
// lead's error keeps its 50-name cap.
func TestRepositoryBeyondTheLeadListCapIsListedAndPickable(t *testing.T) {
	t.Parallel()
	f := newMultiRepoFixture(t)
	added := f.addRepos(t, maxRepoListNames+5)
	last := added[len(added)-1]
	teamID := f.proposeMultiRepo(t)
	view, err := f.rt.tasksService.GetTeam(t.Context(), teamID, "")
	if err != nil {
		t.Fatalf("GetTeam: %v", err)
	}
	if want := len(added) + 2; len(view.Repos) != want || !slices.Contains(view.Repos, last) {
		t.Fatalf("card lists %d names (has %s: %v), want %d including it", len(view.Repos), last, slices.Contains(view.Repos, last), want)
	}
	if lead := listRepos(t.Context(), f.disp.deps.Git, f.root); len(lead) != maxRepoListNames || slices.Contains(lead, last) {
		t.Fatalf("lead list = %d names, want the %d-name cap without %s", len(lead), maxRepoListNames, last)
	}
	edit := editJSON(t, &teams.EditSet{AddTasks: []teams.ProposedTask{addedAgent(last)}})
	if answerErr := f.answerCard(t, "beyond-cap", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, edit); answerErr != nil {
		t.Fatalf("approve with the last repository: %v", answerErr)
	}
	if dispatchErr := f.disp.Dispatch(t.Context(), teamID); dispatchErr != nil {
		t.Fatalf("Dispatch: %v", dispatchErr)
	}
	canon, err := filepath.EvalSymlinks(filepath.Join(f.root, last))
	if err != nil {
		t.Fatal(err)
	}
	id := teamID + "." + pickedAgentID
	req, ok := f.sessions.startFor(id)
	if want := filepath.Join(f.dataDir, "worktrees", repoIDFor(canon), id); !ok || req.Cwd != want {
		t.Fatalf("added agent cwd = %q (started %v), want %q", req.Cwd, ok, want)
	}
}

// TestRepoChoicesAreCachedForAShortTime: repeated reads of a proposed team
// reuse one scan, and the scan is repeated once the injected clock passes the
// TTL.
func TestRepoChoicesAreCachedForAShortTime(t *testing.T) {
	t.Parallel()
	f := newMultiRepoFixture(t)
	teamID := f.proposeMultiRepo(t)
	read := func() []string {
		view, err := f.rt.tasksService.GetTeam(t.Context(), teamID, "")
		if err != nil {
			t.Fatalf("GetTeam: %v", err)
		}
		return view.Repos
	}
	if first := read(); !slices.Equal(first, []string{repoAName, repoBName}) {
		t.Fatalf("first read = %v", first)
	}
	f.addRepos(t, 1)
	if again := read(); len(again) != 2 {
		t.Fatalf("read inside the TTL = %v, want the cached two names", again)
	}
	f.clk.Advance(repoChoiceTTL + time.Second)
	if fresh := read(); len(fresh) != 3 || fresh[0] != "repo-000" {
		t.Fatalf("read after the TTL = %v, want the new repository too", fresh)
	}
}

// TestApproveValidatesRepoPicksFresh: a repository created after the card's
// list was cached is accepted on approve, and one removed after it is refused,
// because approve reads the file system and never the cache.
func TestApproveValidatesRepoPicksFresh(t *testing.T) {
	t.Parallel()
	f := newMultiRepoFixture(t)
	doomed := f.addRepos(t, 1)[0]
	teamID := f.proposeMultiRepo(t)
	if view, err := f.rt.tasksService.GetTeam(t.Context(), teamID, ""); err != nil || !slices.Contains(view.Repos, doomed) {
		t.Fatalf("first read = %v (%v), want it to list %s", view.Repos, err, doomed)
	}
	fresh := "repo-new"
	initRepo(t, filepath.Join(f.root, fresh))
	if err := os.RemoveAll(filepath.Join(f.root, doomed, ".git")); err != nil {
		t.Fatal(err)
	}
	gone := editJSON(t, &teams.EditSet{AddTasks: []teams.ProposedTask{addedAgent(doomed)}})
	if err := f.answerCard(t, "removed-repo", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, gone); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("pick of a repository removed after the cache = %v, want invalid_argument", err)
	}
	created := editJSON(t, &teams.EditSet{AddTasks: []teams.ProposedTask{addedAgent(fresh)}})
	if err := f.answerCard(t, "new-repo", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, created); err != nil {
		t.Fatalf("pick of a repository created after the cache: %v", err)
	}
}

// TestScanReposHonoursItsLimit: the limit bounds the names a listing returns.
func TestScanReposHonoursItsLimit(t *testing.T) {
	t.Parallel()
	f := newMultiRepoFixture(t)
	f.addRepos(t, 3)
	if got := scanRepos(t.Context(), f.disp.deps.Git, f.root, 2); len(got) != 2 {
		t.Fatalf("scanRepos with limit 2 = %v", got)
	}
}

// TestRepoDiscoveryWorksForARootBehindASymlink: a root reached through a
// symlinked parent (as /var is on macOS, and as a user's home may be) lists its
// repositories and validates a pick, while a repository symlinked in from
// outside the root is still refused. Roots are canonical in the host, but the
// helpers must not depend on that.
func TestRepoDiscoveryWorksForARootBehindASymlink(t *testing.T) {
	t.Parallel()
	git := newMultiRepoFixture(t).disp.deps.Git
	root := symlinkedRepoRoot(t)

	if got := scanRepos(t.Context(), git, root, maxRepoChoiceNames); !slices.Equal(got, []string{"svc-a"}) {
		t.Fatalf("scanRepos through a symlinked parent = %v, want [svc-a]", got)
	}
	if name, ok := discoverRepo(t.Context(), git, root, "svc-a"); !ok || name != "svc-a" {
		t.Fatalf("discoverRepo svc-a = %q, %v, want it found", name, ok)
	}
	for _, name := range []string{escapeLink, "..", "../real", outsideDir} {
		if _, ok := discoverRepo(t.Context(), git, root, name); ok {
			t.Errorf("discoverRepo(%q) found a repository outside the root", name)
		}
	}
	if _, usable, err := usableRepoDir(t.Context(), git, root, "svc-a"); err != nil || !usable {
		t.Fatalf("usableRepoDir svc-a = %v, %v, want usable", usable, err)
	}
	if _, usable, err := usableRepoDir(t.Context(), git, root, escapeLink); err != nil || usable {
		t.Fatalf("usableRepoDir of a repository symlinked from outside the root = %v, %v, want refused", usable, err)
	}
}

// symlinkedRepoRoot builds a root holding the repository svc-a and a symlink
// to a repository outside it, and returns the root's path through a symlinked
// parent directory.
func symlinkedRepoRoot(t *testing.T) string {
	t.Helper()
	base := t.TempDir()
	realRoot := filepath.Join(base, "real", "root")
	if err := os.MkdirAll(realRoot, 0o750); err != nil {
		t.Fatal(err)
	}
	initRepo(t, filepath.Join(realRoot, "svc-a"))
	outside := filepath.Join(base, outsideDir)
	initRepo(t, outside)
	if err := os.Symlink(outside, filepath.Join(realRoot, escapeLink)); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(base, "real"), filepath.Join(base, "link")); err != nil {
		t.Fatal(err)
	}
	return filepath.Join(base, "link", "root")
}
