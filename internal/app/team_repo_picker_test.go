package app

import (
	"encoding/json"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
)

const (
	pickedAgentID = "added-1"
	unknownTaskID = "no-such-task"
	escapeLink    = "escape"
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
