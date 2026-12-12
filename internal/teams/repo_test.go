package teams

import (
	"encoding/json"
	"errors"
	"strings"
	"testing"
)

const (
	repoTestEscape = "../x"
	repoTestSvc    = "svc"
	repoTestLead   = "lead"
	repoTestMgr    = "mgr"
	repoTestRoot   = "root-repo"
)

// TestValidateRepoPathShapes pins the shape rules of a task's repo (Q-119,
// FUG-218): empty and clean relative paths pass; escapes and odd shapes fail
// without echoing the value.
func TestValidateRepoPathShapes(t *testing.T) {
	t.Parallel()
	good := []string{"", "fsap-audit-service", "group/service", "a.b_c-d"}
	for _, repo := range good {
		if err := ValidateRepoPath(repo); err != nil {
			t.Errorf("ValidateRepoPath(%q) = %v, want nil", repo, err)
		}
	}
	bad := []string{"..", repoTestEscape, "a/../b", "/etc", "C:x", `a\b`, "./x", "x/", "a//b", ".", "x/.git", "x\ny", "x\x00", strings.Repeat("a", MaxRepoPathBytes+1)}
	for _, repo := range bad {
		err := ValidateRepoPath(repo)
		if !errors.Is(err, ErrInvalidSpec) {
			t.Errorf("ValidateRepoPath(%q) = %v, want ErrInvalidSpec", repo, err)
			continue
		}
		if len(repo) > 3 && strings.Contains(err.Error(), repo) {
			t.Errorf("error for %q echoes the value: %v", repo, err)
		}
	}
}

// TestProposalRejectsBadRepo checks the proposal validator applies the shape
// rule to every task.
func TestProposalRejectsBadRepo(t *testing.T) {
	t.Parallel()
	in := validProposalInput()
	in.Tasks[1].Repo = "../outside"
	if _, err := ValidateProposal(in, testCatalog()); !errors.Is(err, ErrInvalidSpec) {
		t.Fatalf("ValidateProposal with ../ repo = %v, want ErrInvalidSpec", err)
	}
	in.Tasks[1].Repo = repoTestSvc
	if _, err := ValidateProposal(in, testCatalog()); err != nil {
		t.Fatalf("ValidateProposal with a clean repo = %v", err)
	}
}

// TestInheritReposFillsChildren checks a child works where its parent does
// unless it names its own repo.
func TestInheritReposFillsChildren(t *testing.T) {
	t.Parallel()
	tasks := []ProposedTask{
		{ID: repoTestLead, Repo: repoTestRoot},
		{ID: repoTestMgr, ParentTaskID: repoTestLead},
		{ID: "m1", ParentTaskID: repoTestMgr},
		{ID: "m2", ParentTaskID: repoTestMgr, Repo: "own"},
		{ID: "orphan", ParentTaskID: "missing"},
	}
	InheritRepos(tasks)
	want := map[string]string{repoTestLead: repoTestRoot, repoTestMgr: repoTestRoot, "m1": repoTestRoot, "m2": "own", "orphan": ""}
	for i := range tasks {
		if tasks[i].Repo != want[tasks[i].ID] {
			t.Errorf("task %s repo = %q, want %q", tasks[i].ID, tasks[i].Repo, want[tasks[i].ID])
		}
	}
}

// TestSpecWithoutRepoStillDecodes keeps sealed specs and proposals written
// before the field existed readable (empty repo means the root).
func TestSpecWithoutRepoStillDecodes(t *testing.T) {
	t.Parallel()
	var spec ProtectedTaskContent
	if err := json.Unmarshal([]byte(`{"goal":"g","write_scope":[]}`), &spec); err != nil || spec.Repo != "" {
		t.Fatalf("old spec decode = (%q, %v)", spec.Repo, err)
	}
	var in ProposalInput
	old := `{"title":"t","brief":"b","tasks":[{"id":"a","team_role":"lead","role":"r","goal":"g","write_scope":[],"deliverable":"report"}]}`
	if err := json.Unmarshal([]byte(old), &in); err != nil || in.Tasks[0].Repo != "" {
		t.Fatalf("old proposal decode = (%q, %v)", in.Tasks[0].Repo, err)
	}
	task := ProposedTask{ID: "a", Repo: repoTestSvc}
	taskSpec := task.TaskSpec()
	if got := taskSpec.ProtectedContent().Repo; got != repoTestSvc {
		t.Fatalf("sealed repo = %q, want svc", got)
	}
}

// TestTaskRepoEditsDecodeAndApply pins the card's repository edit: the repo of
// a kept task is replaced, the input plan stays untouched, and a missing task,
// an empty name or a badly shaped name is refused without echoing the value.
func TestTaskRepoEditsDecodeAndApply(t *testing.T) {
	t.Parallel()
	in := validProposalInput()
	target := in.Tasks[1].ID
	edit, err := DecodeEditSet([]byte(`{"version":1,"task_repos":[{"task_id":"` + target + `","repo":"svc"}]}`))
	if err != nil {
		t.Fatalf("DecodeEditSet: %v", err)
	}
	edited, err := ApplyEdits(edit, in, testCatalog(), nil)
	if err != nil {
		t.Fatalf("ApplyEdits: %v", err)
	}
	if got := findTask(edited, target).Repo; got != repoTestSvc {
		t.Fatalf("edited repo = %q, want svc", got)
	}
	if in.Tasks[1].Repo != "" {
		t.Fatalf("input repo = %q, want the plan unchanged", in.Tasks[1].Repo)
	}
	missing := &EditSet{Version: EditSetVersion, TaskRepos: []TaskRepoEdit{{TaskID: "ghost", Repo: repoTestSvc}}}
	if _, missingErr := ApplyEdits(missing, in, testCatalog(), nil); !errors.Is(missingErr, ErrMissingDependency) {
		t.Fatalf("edit of an unknown task = %v, want ErrMissingDependency", missingErr)
	}
	for _, body := range []string{
		`{"version":1,"task_repos":[{"task_id":"","repo":"svc"}]}`,
		`{"version":1,"task_repos":[{"task_id":"a","repo":""}]}`,
		`{"version":1,"task_repos":[{"task_id":"a","repo":"../x"}]}`,
		`{"version":1,"task_repos":[{"task_id":"a","repo":"/etc"}]}`,
	} {
		if _, badErr := DecodeEditSet([]byte(body)); !errors.Is(badErr, ErrInvalidSpec) {
			t.Errorf("DecodeEditSet(%s) = %v, want ErrInvalidSpec", body, badErr)
		}
	}
	tooMany := &EditSet{Version: EditSetVersion, TaskRepos: make([]TaskRepoEdit, MaxProposalTasks+1)}
	raw, err := json.Marshal(tooMany)
	if err != nil {
		t.Fatal(err)
	}
	if _, manyErr := DecodeEditSet(raw); !errors.Is(manyErr, ErrInvalidSpec) {
		t.Fatalf("too many repo edits = %v, want ErrInvalidSpec", manyErr)
	}
}
