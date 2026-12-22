package app

// TH-E11: a team proposal names optional work items (task-hub TH-12). The
// tool refuses a malformed reference invalid_argument, accepts an unknown
// project with a card warning, links nothing before the user approves,
// links the decided items on approval (removed items never link), links a
// started task's session, and fugue_team_amend attaches items to new tasks.

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/workitems"
)

// assertInvalidArgument fails the test unless err carries the
// invalid_argument code.
func assertInvalidArgument(t *testing.T, err error) {
	t.Helper()
	if err == nil {
		t.Fatalf("expected an invalid_argument error, got nil")
	}
	if errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("error code = %s, want invalid_argument", errcode.CodeOf(err))
	}
}

// teamWorkItemsTOML is the global-tier Jira config of the TH-E11 fixtures:
// one configured site and one known project, so a PROJ key resolves and a
// ZZZ key warns.
const teamWorkItemsTOML = "[workitems.jira]\nsites = [\"acme.atlassian.net\"]\nprojects = [\"PROJ\"]\n"

const (
	testUnknownKey = "ZZZ-9"
	testJiraKey123 = "PROJ-123"
	testJiraKey124 = "PROJ-124"
)

func newTeamWorkItemsFixture(t *testing.T) *teamProposalFixture {
	t.Helper()
	return newTeamFixtureWithHomeConfig(t, "", teamWorkItemsTOML, true, "")
}

func newTeamWorkItemsDispatchFixture(t *testing.T) *dispatchFixture {
	t.Helper()
	return newDispatchFixtureWithHomeConfig(t, true, teamWorkItemsTOML, true)
}

// createLocalWorkItem creates one local item in the fixture workspace and
// returns its board key.
func createLocalWorkItem(t *testing.T, f *teamProposalFixture, title string) string {
	t.Helper()
	item, err := f.rt.workitems.CreateLocalItem(t.Context(), &workitems.CreateLocalInput{
		WorkspaceID: f.wsID, WorkspaceName: teamTestWorkspace, Title: title, StatusCategory: workitems.StatusInProgress,
	})
	if err != nil {
		t.Fatalf("create local work item: %v", err)
	}
	return item.BoardKey
}

// linkedItemOf returns the item a key names (Jira first, then the local
// board), failing when the key resolves to none or several.
func linkedItemOf(t *testing.T, f *teamProposalFixture, key string) workitems.WorkItem {
	t.Helper()
	matches, err := f.rt.workitems.FindJiraByKey(t.Context(), key)
	if err != nil {
		t.Fatalf("find jira item %s: %v", key, err)
	}
	if len(matches) == 0 {
		matches, err = f.rt.workitems.FindLocalByKey(t.Context(), f.wsID, key)
		if err != nil {
			t.Fatalf("find local item %s: %v", key, err)
		}
	}
	if len(matches) != 1 {
		t.Fatalf("key %s resolved to %d items, want 1", key, len(matches))
	}
	item, err := f.rt.workitems.GetWorkItem(t.Context(), matches[0].ItemID)
	if err != nil {
		t.Fatalf("get work item %s: %v", key, err)
	}
	return item
}

// teamLinkOf returns the item's link to the team, or nil when none exists.
func teamLinkOf(item *workitems.WorkItem, teamID string, source workitems.LinkSource) *workitems.Link {
	for i := range item.Links {
		l := &item.Links[i]
		if l.TargetKind == workitems.TargetTeam && l.TargetRef == teamID && l.Source == source {
			return l
		}
	}
	return nil
}

func sessionLinkOf(item *workitems.WorkItem, sessionID string) *workitems.Link {
	for i := range item.Links {
		l := &item.Links[i]
		if l.TargetKind == workitems.TargetSession && l.TargetRef == sessionID && l.Source == workitems.LinkSourceTeamTask {
			return l
		}
	}
	return nil
}

func assertTeamLink(t *testing.T, f *teamProposalFixture, key, teamID string, source workitems.LinkSource) {
	t.Helper()
	item := linkedItemOf(t, f, key)
	l := teamLinkOf(&item, teamID, source)
	if l == nil || l.State != workitems.LinkStateLinked {
		t.Fatalf("work item %s has no linked %s team link to %s", key, source, teamID)
	}
}

// assertNoLink fails when the item a key names carries a TH-12 team link.
// An item that does not exist at all has nothing linked either, so absence
// passes: TH-12 never creates an item for a key nobody decided on.
func assertNoLink(t *testing.T, f *teamProposalFixture, key, teamID string) {
	t.Helper()
	matches, err := f.rt.workitems.FindJiraByKey(t.Context(), key)
	if err == nil && len(matches) == 0 {
		matches, err = f.rt.workitems.FindLocalByKey(t.Context(), f.wsID, key)
	}
	if err != nil {
		t.Fatalf("find item %s: %v", key, err)
	}
	if len(matches) == 0 {
		return
	}
	item, err := f.rt.workitems.GetWorkItem(t.Context(), matches[0].ItemID)
	if err != nil {
		t.Fatalf("get work item %s: %v", key, err)
	}
	if l := teamLinkOf(&item, teamID, workitems.LinkSourceTeamProposal); l != nil {
		t.Fatalf("work item %s unexpectedly carries a team_proposal link to %s", key, teamID)
	}
	if l := teamLinkOf(&item, teamID, workitems.LinkSourceTeamTask); l != nil {
		t.Fatalf("work item %s unexpectedly carries a team_task link to %s", key, teamID)
	}
}

// proposalWithItems returns the valid proposal with a team-level item list
// and one task-level item on t-a.
func proposalWithItems(teamItems []string, taskItem string) *ProposeArgs {
	args := validTeamProposalArgs()
	args.WorkItems = teamItems
	if taskItem != "" {
		args.Tasks[1].WorkItem = taskItem
	}
	return args
}

// TestTHE11MalformedWorkItemIsRefused pins the invalid_argument refusal of a
// reference that is neither a Jira key, a browse URL, nor a local key, so
// the model fixes it and calls again.
func TestTHE11MalformedWorkItemIsRefused(t *testing.T) {
	t.Parallel()
	f := newTeamWorkItemsFixture(t)
	for name, bad := range map[string]string{
		"lowercase key":   "pro-7",
		"missing number":  "PROJ-",
		"leading zero":    "PROJ-007",
		"prefix too long": "TOOLONGPROJECT-1",
		"not a key":       "the payment work",
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			_, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, proposalWithItems([]string{bad}, ""))
			assertInvalidArgument(t, err)
		})
	}
	// The tool boundary refuses too: the vendor sees an error result.
	raw, err := json.Marshal(proposalWithItems([]string{"pro-7"}, ""))
	if err != nil {
		t.Fatalf("marshal proposal args: %v", err)
	}
	result, callErr := f.tools.Call(t.Context(), f.binding, teamProposeToolName, raw)
	if callErr != nil {
		t.Fatalf("fugue_team_propose: %v", callErr)
	}
	if !result.IsError {
		t.Fatalf("the tool accepted a malformed work item reference")
	}
}

// TestTHE11BrowseURLNormalizesAndUnknownProjectWarns pins the accepted
// values: a browse URL on the configured site lands as its key in the sealed
// plan, and an unknown project is accepted for the card to warn about.
func TestTHE11BrowseURLNormalizesAndUnknownProjectWarns(t *testing.T) {
	t.Parallel()
	f := newTeamWorkItemsFixture(t)
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, proposalWithItems(
		[]string{"https://acme.atlassian.net/browse/PROJ-12", testUnknownKey}, "",
	))
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	raw, err := f.hp.vendorStore.OpenTeamEventPayload(t.Context(), teamID, teamProposedSequence)
	if err != nil {
		t.Fatalf("open the sealed plan: %v", err)
	}
	var input teams.ProposalInput
	if uErr := json.Unmarshal(raw, &input); uErr != nil {
		t.Fatalf("decode the sealed plan: %v", uErr)
	}
	if len(input.WorkItems) != 2 || input.WorkItems[0] != "PROJ-12" || input.WorkItems[1] != testUnknownKey {
		t.Fatalf("sealed work items = %v, want the URL normalized to PROJ-12 and %s kept", input.WorkItems, testUnknownKey)
	}
	view, err := f.rt.tasksService.GetTeam(t.Context(), teamID, "")
	if err != nil {
		t.Fatalf("GetTeam: %v", err)
	}
	if len(view.WorkItems) != 2 {
		t.Fatalf("team chips = %d, want 2", len(view.WorkItems))
	}
	assertTeamWorkItemChip(t, view.WorkItems[0], "PROJ-12", false)
	assertTeamWorkItemChip(t, view.WorkItems[1], testUnknownKey, true)
}

func assertTeamWorkItemChip(t *testing.T, chip TeamWorkItemView, wantKey string, wantUnknown bool) {
	t.Helper()
	if chip.Key != wantKey || chip.UnknownProject != wantUnknown {
		t.Fatalf("chip = %+v, want key=%s unknownProject=%v", chip, wantKey, wantUnknown)
	}
}

// TestTHE11NoLinksBeforeApprovalAndOnApproval pins the deferred links:
// nothing links while the card is pending; approval links the team-level
// items with source=team_proposal and the task item with source=team_task,
// and a snapshot title hydrates the chip.
func TestTHE11NoLinksBeforeApprovalAndOnApproval(t *testing.T) {
	t.Parallel()
	f := newTeamWorkItemsFixture(t)
	localKey := createLocalWorkItem(t, f, "Refund the checkout flow")
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, proposalWithItems(
		[]string{testJiraKey123, localKey}, testJiraKey124,
	))
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	for _, key := range []string{testJiraKey123, localKey, testJiraKey124} {
		assertNoLink(t, f, key, teamID)
	}
	if answerErr := f.answerCard(t, "th-e11-approve", teamProposeToolName, teamDecisionQuestionID, decisionApprove, ""); answerErr != nil {
		t.Fatalf("approve: %v", answerErr)
	}
	assertTeamLink(t, f, testJiraKey123, teamID, workitems.LinkSourceTeamProposal)
	assertTeamLink(t, f, localKey, teamID, workitems.LinkSourceTeamProposal)
	assertTeamLink(t, f, testJiraKey124, teamID, workitems.LinkSourceTeamTask)

	// The task chip hydrates from the item the link created: key, kind and
	// title while the vault is unlocked.
	view, err := f.rt.tasksService.GetTeam(t.Context(), teamID, "")
	if err != nil {
		t.Fatalf("GetTeam: %v", err)
	}
	var taskChip *TaskNodeView
	for i := range view.Tasks {
		if strings.HasSuffix(view.Tasks[i].TaskID, "."+teamTestTaskA) {
			taskChip = &view.Tasks[i]
		}
	}
	if taskChip == nil || taskChip.WorkItem == nil || taskChip.WorkItem.Key != testJiraKey124 {
		t.Fatalf("task chip = %+v, want %s on %s", taskChip, testJiraKey124, teamTestTaskA)
	}
	if taskChip.WorkItem.UnknownProject {
		t.Fatalf("task chip of %s must not warn: the project is configured", testJiraKey124)
	}
}

// TestTHE11RemovedItemsNeverLink pins the edit half: an approval whose edit
// document drops a work item links the kept one only, and the dropped one
// never becomes a link.
func TestTHE11RemovedItemsNeverLink(t *testing.T) {
	t.Parallel()
	f := newTeamWorkItemsFixture(t)
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, proposalWithItems([]string{testJiraKey123, "PROJ-456"}, ""))
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	edits := `{"version":1,"work_items":["` + testJiraKey123 + `"]}`
	if answerErr := f.answerCard(t, "th-e11-edited", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, edits); answerErr != nil {
		t.Fatalf("approve with edits: %v", answerErr)
	}
	assertTeamLink(t, f, testJiraKey123, teamID, workitems.LinkSourceTeamProposal)
	assertNoLink(t, f, "PROJ-456", teamID)
}

// TestTHE11InvalidEditWorkItemKeepsTheCardAnswerable pins the fail-closed
// answer path: a URL (or any non-key) in the edit document is refused
// invalid_argument and the proposal stays pending with its card answerable.
func TestTHE11InvalidEditWorkItemKeepsTheCardAnswerable(t *testing.T) {
	t.Parallel()
	f := newTeamWorkItemsFixture(t)
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, proposalWithItems([]string{testJiraKey123}, ""))
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	edits := `{"version":1,"work_items":["https://acme.atlassian.net/browse/` + testJiraKey123 + `"]}`
	answerErr := f.answerCard(t, "th-e11-bad-edit", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, edits)
	if answerErr == nil {
		t.Fatalf("the edit document with a URL was accepted")
	}
	assertInvalidArgument(t, answerErr)
	assertNoLink(t, f, testJiraKey123, teamID)
	if answerErr := f.answerCard(t, "th-e11-plain", teamProposeToolName, teamDecisionQuestionID, decisionApprove, ""); answerErr != nil {
		t.Fatalf("the card is no longer answerable: %v", answerErr)
	}
	assertTeamLink(t, f, testJiraKey123, teamID, workitems.LinkSourceTeamProposal)
}

// TestTHE11TaskSessionLinksOnStart pins the session half: a started task's
// named item links the running session with source=team_task, for the lead
// bound to the proposing session and for a child's fresh session.
func TestTHE11TaskSessionLinksOnStart(t *testing.T) {
	t.Parallel()
	f := newTeamWorkItemsDispatchFixture(t)
	args := validTeamProposalArgs()
	args.Tasks[0].WorkItem = testJiraKey123
	args.Tasks[1].WorkItem = testJiraKey124
	teamID := f.approve(t, args, decisionApprove, "")
	if err := f.disp.Dispatch(t.Context(), teamID); err != nil {
		t.Fatalf("Dispatch: %v", err)
	}
	tasks := f.tasks(t, teamID)
	for _, key := range []string{teamTestLeadTask, teamTestTaskA} {
		task := tasks[teamID+"."+key]
		if task.SessionID == "" {
			t.Fatalf("task %s has no session", key)
		}
		item := linkedItemOf(t, f.teamProposalFixture, map[string]string{teamTestLeadTask: testJiraKey123, teamTestTaskA: testJiraKey124}[key])
		if sessionLinkOf(&item, task.SessionID) == nil {
			t.Fatalf("work item of %s has no team_task session link to %s", key, task.SessionID)
		}
	}
}

// TestTHE11AmendAttachesWorkItemToNewTask pins the amend half: the amend
// card carries the new task's item, approval seals the spec with it and
// links it team_task; the team-level list links team_proposal.
func TestTHE11AmendAttachesWorkItemToNewTask(t *testing.T) {
	t.Parallel()
	f := newTeamWorkItemsFixture(t)
	teamID := proposeApprovedTeam(t, f, "th-e11-team")
	args := amendCardArgs(teamID)
	args[amendArgAddTasks] = []map[string]any{
		{
			amendArgTaskID: teamTestTaskC, amendArgParent: teamTestLeadTask, amendArgTeamRole: string(teams.RoleMember), amendArgRole: teamTestWriterRole,
			amendArgGoal: "Write the summary", amendArgScope: []string{"docs/summary.md"}, amendArgDeliver: string(teams.DeliverableReport),
			"work_item": "PROJ-777",
		},
	}
	args["work_items"] = []string{"PROJ-888"}
	f.amendThroughTool(t, args)
	assertNoLink(t, f, "PROJ-777", teamID)
	assertNoLink(t, f, "PROJ-888", teamID)
	if answerErr := f.answerCard(t, "th-e11-amend", teamAmendToolName, teamAmendQuestionID, decisionApprove, ""); answerErr != nil {
		t.Fatalf("approve the amend: %v", answerErr)
	}
	assertTeamLink(t, f, "PROJ-777", teamID, workitems.LinkSourceTeamTask)
	assertTeamLink(t, f, "PROJ-888", teamID, workitems.LinkSourceTeamProposal)
	raw, err := f.hp.vendorStore.OpenTaskSpec(t.Context(), teamID, teamID+"."+teamTestTaskC)
	if err != nil {
		t.Fatalf("open the added task spec: %v", err)
	}
	var spec teams.ProtectedTaskContent
	if err := json.Unmarshal(raw, &spec); err != nil {
		t.Fatalf("decode the added task spec: %v", err)
	}
	if spec.WorkItem != "PROJ-777" {
		t.Fatalf("added task spec work_item = %q, want PROJ-777", spec.WorkItem)
	}
}

// TestTHE11LocalSingleCharPrefixKey verifies that a 1-character local board
// key (such as F-1 for workspace "fugue") is accepted across propose, amend,
// and approve-with-edits, while malformed keys (lowercase, zero, URL) are
// rejected with a key-format message rather than a misleading "URL" error.
func TestTHE11LocalSingleCharPrefixKey(t *testing.T) {
	t.Parallel()
	f := newTeamWorkItemsFixture(t)
	const singleCharWS = "F"
	created1, err := f.rt.workitems.CreateLocalItem(t.Context(), &workitems.CreateLocalInput{
		WorkspaceID:       f.wsID,
		WorkspaceName:     singleCharWS,
		KeyPrefixOverride: "F",
		Title:             "Single-char prefix local item 1",
		StatusCategory:    workitems.StatusTodo,
	})
	if err != nil {
		t.Fatalf("CreateLocalItem 1: %v", err)
	}
	if created1.BoardKey != "F-1" {
		t.Fatalf("created1.BoardKey = %q, want F-1", created1.BoardKey)
	}
	created2, err := f.rt.workitems.CreateLocalItem(t.Context(), &workitems.CreateLocalInput{
		WorkspaceID:    f.wsID,
		WorkspaceName:  singleCharWS,
		Title:          "Single-char prefix local item 2",
		StatusCategory: workitems.StatusTodo,
	})
	if err != nil {
		t.Fatalf("CreateLocalItem 2: %v", err)
	}
	if created2.BoardKey != "F-2" {
		t.Fatalf("created2.BoardKey = %q, want F-2", created2.BoardKey)
	}

	// Propose with F-1 on team level and F-2 on task level.
	args := validTeamProposalArgs()
	args.WorkItems = []string{"F-1"}
	args.Tasks[0].WorkItem = "F-2"
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, args)
	if err != nil {
		t.Fatalf("Propose with F-1/F-2: %v", err)
	}

	// Invalid edit keys must be rejected with a key-format error, not "not URLs".
	for _, bad := range []string{"f-1", "F-0", "https://acme.atlassian.net/browse/PROJ-123"} {
		badEdits := `{"version":1,"work_items":["` + bad + `"]}`
		badErr := f.answerCard(t, "th-e11-bad-"+bad, teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, badEdits)
		assertInvalidArgument(t, badErr)
		if strings.Contains(badErr.Error(), "not URLs") {
			t.Fatalf("error for %q still mentions 'not URLs': %v", bad, badErr)
		}
		if !strings.Contains(badErr.Error(), "key") {
			t.Fatalf("error for %q should describe invalid key format: %v", bad, badErr)
		}
	}

	// Approve with edits naming F-1 (and swapping task work item to F-1 / F-2) must succeed.
	edits := `{"version":1,"work_items":["F-1"],"task_work_items":[{"task_id":"` + teamTestTaskA + `","work_item":"F-2"}]}`
	if answerErr := f.answerCard(t, "th-e11-local-f1", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, edits); answerErr != nil {
		t.Fatalf("approve with edits containing F-1: %v", answerErr)
	}
	assertTeamLink(t, f, "F-1", teamID, workitems.LinkSourceTeamProposal)
	assertTeamLink(t, f, "F-2", teamID, workitems.LinkSourceTeamTask)
}
