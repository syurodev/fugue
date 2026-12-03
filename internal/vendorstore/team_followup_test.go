package vendorstore

import (
	"errors"
	"testing"
)

const (
	outcomeNoDiff   = "complete_no_diff"
	outcomeRevision = "revision"
)

const followUpSpecJSON = `{"goal":"g","write_scope":[],"follow_up_of":"x","follow_up_by":"agent","follow_up_message":"fix it"}`

// snapshotOf reads the team snapshot and fails the test when it cannot.
func snapshotOf(t *testing.T, s *Store, teamID string) (TeamRecord, []TaskRecord) {
	t.Helper()
	rec, tasks, err := s.TeamSnapshot(t.Context(), teamID)
	if err != nil {
		t.Fatalf("TeamSnapshot(%s): %v", teamID, err)
	}
	return rec, tasks
}

// completeTask drives a queued task to done through the events of §3.1.
func completeTask(t *testing.T, s *Store, teamID, taskID, tag string) {
	t.Helper()
	steps := []*AppendTeamEventInput{
		{EventID: "as" + tag, TaskID: taskID, EventType: EventTaskAssigned, SessionID: "sess-" + tag},
		{EventID: "st" + tag, TaskID: taskID, EventType: EventTaskStarted},
		{EventID: "rp" + tag, TaskID: taskID, EventType: EventTaskReported},
		{EventID: "ck" + tag, TaskID: taskID, EventType: EventTaskCheckCompleted, Outcome: "passed"},
		{EventID: "rv" + tag, TaskID: taskID, EventType: EventTaskReviewed, Outcome: outcomeNoDiff},
	}
	for _, ev := range steps {
		rec, _ := snapshotOf(t, s, teamID)
		if _, err := s.AppendTeamEvent(t.Context(), teamID, rec.LastSeq, ev); err != nil {
			t.Fatalf("complete %s: %s: %v", taskID, ev.EventType, err)
		}
	}
}

func followUpOf(t *testing.T, s *Store, teamID, oldID, by, tag string, limit int) (FollowUpResult, error) {
	t.Helper()
	rec, _ := snapshotOf(t, s, teamID)
	return s.FollowUpTask(t.Context(), teamID, &FollowUpInput{
		ExpectedSeq: rec.LastSeq, OldTaskID: oldID, CreatedEventID: "fu-" + tag,
		By: by, Mode: FollowUpFresh, Reason: "no_handle", ProtectedSpec: []byte(followUpSpecJSON), ChainLimit: limit,
	})
}

func followUpSeed(t *testing.T) (*Store, string, string) {
	t.Helper()
	s, _, _ := protectedStore(t)
	rec := seedMailboxTeam(t, s)
	_, tasks := snapshotOf(t, s, rec.TeamID)
	_, childID := roleTasksInTeam(t, tasks)
	completeTask(t, s, rec.TeamID, childID, "c")
	return s, rec.TeamID, childID
}

// agentFollowUpChain follows root up three times as the agent, completing each
// one, and returns the last follow-up's ID.
func agentFollowUpChain(t *testing.T, s *Store, teamID, root string) string {
	t.Helper()
	prev := root
	for i, want := range []string{root + "~f1", root + "~f2", root + "~f3"} {
		res, err := followUpOf(t, s, teamID, prev, FollowUpByAgent, want, 3)
		if err != nil {
			t.Fatalf("agent follow-up %d: %v", i+1, err)
		}
		task := res.NewTask
		if task.TaskID != want || task.FollowUpOf != prev || task.FollowUpMode != FollowUpFresh || task.FollowUpBy != FollowUpByAgent ||
			task.State != TaskStateQueued || len(task.DependsOn) != 1 || task.DependsOn[0] != prev || res.ChainTotal != i+1 {
			t.Fatalf("follow-up %d = %+v (total %d), want %s of %s, queued, depends on it", i+1, task, res.ChainTotal, want, prev)
		}
		completeTask(t, s, teamID, task.TaskID, want)
		prev = task.TaskID
	}
	return prev
}

func TestFollowUpTaskCountsTheChainAndBindsOnlyTheAgent(t *testing.T) {
	t.Parallel()
	s, teamID, root := followUpSeed(t)
	prev := agentFollowUpChain(t, s, teamID, root)

	if _, err := followUpOf(t, s, teamID, prev, FollowUpByAgent, "a4", 3); !errors.Is(err, ErrFollowUpLimitReached) {
		t.Fatalf("4th agent follow-up = %v, want ErrFollowUpLimitReached", err)
	}
	rec, tasks := snapshotOf(t, s, teamID)
	if rec.TaskCount != len(tasks) {
		t.Fatalf("snapshot = (%+v), task count differs from %d tasks", rec, len(tasks))
	}
	before := len(tasks)

	// The user is not limited but is counted.
	res, err := followUpOf(t, s, teamID, prev, FollowUpByUser, "u4", 0)
	if err != nil || res.ChainTotal != 4 || res.ChainByUser != 1 || res.NewTask.TaskID != root+"~f4" {
		t.Fatalf("user follow-up = (%+v, %v), want ~f4 with chain 4, 1 by the user", res, err)
	}
	completeTask(t, s, teamID, res.NewTask.TaskID, "f4")
	// The user's follow-up makes the agent reach the limit sooner...
	if _, err = followUpOf(t, s, teamID, res.NewTask.TaskID, FollowUpByAgent, "a5", 3); !errors.Is(err, ErrFollowUpLimitReached) {
		t.Fatalf("agent after the user's follow-up = %v, want ErrFollowUpLimitReached", err)
	}
	// ...and an approved amend raising the chain limit lets it go on.
	if res, err = followUpOf(t, s, teamID, res.NewTask.TaskID, FollowUpByAgent, "a5b", 5); err != nil || res.ChainTotal != 5 {
		t.Fatalf("agent under a raised limit = (%+v, %v), want chain 5", res, err)
	}
	if _, after := snapshotOf(t, s, teamID); len(after) != before+2 {
		t.Fatalf("tasks = %d, want %d: a refused follow-up must leave nothing behind", len(after), before+2)
	}
}

func TestFollowUpTaskRetryIsNotAFollowUp(t *testing.T) {
	t.Parallel()
	s, teamID, root := followUpSeed(t)

	res, err := followUpOf(t, s, teamID, root, FollowUpByAgent, "1", 3)
	if err != nil {
		t.Fatal(err)
	}
	f1 := res.NewTask.TaskID
	rec, _ := snapshotOf(t, s, teamID)
	seq := failTaskEvent(t, s, teamID, f1, rec.LastSeq, "ff1")
	retried, err := s.RetryTask(t.Context(), teamID, f1, &TaskRetryInput{ExpectedSeq: seq, SupersededEventID: "sup-f1", CreatedEventID: "cre-f1"})
	if err != nil {
		t.Fatalf("RetryTask(follow-up): %v", err)
	}
	r := retried.NewTask
	if r.TaskID != f1+"~r1" || r.RetryOf != f1 || r.FollowUpOf != root || r.FollowUpMode != FollowUpFresh {
		t.Fatalf("retried follow-up = %+v, want %s~r1 retry of %s, still a follow-up of %s, fresh", r, f1, f1, root)
	}
	completeTask(t, s, teamID, r.TaskID, "r1")
	// The retry added no follow-up: the next one is number 2, not 3.
	res, err = followUpOf(t, s, teamID, r.TaskID, FollowUpByAgent, "2", 3)
	if err != nil || res.NewTask.TaskID != root+"~f2" || res.ChainTotal != 2 {
		t.Fatalf("follow-up after a retry = (%+v, %v), want %s~f2 with chain 2", res, err, root)
	}
}

func TestFollowUpTaskRefusals(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	rec := seedMailboxTeam(t, s)
	_, tasks := snapshotOf(t, s, rec.TeamID)
	leadID, childID := roleTasksInTeam(t, tasks)

	if _, err := followUpOf(t, s, rec.TeamID, childID, FollowUpByAgent, "q", 3); !errors.Is(err, ErrTaskNotDone) {
		t.Fatalf("follow-up of a queued task = %v, want ErrTaskNotDone", err)
	}
	completeTask(t, s, rec.TeamID, childID, "c")
	if _, err := followUpOf(t, s, rec.TeamID, leadID, FollowUpByUser, "l", 0); err == nil {
		t.Fatal("follow-up of the lead task succeeded")
	}
	if _, err := followUpOf(t, s, rec.TeamID, "nope", FollowUpByUser, "n", 0); !errors.Is(err, ErrTaskNotFound) {
		t.Fatalf("follow-up of a missing task = %v, want ErrTaskNotFound", err)
	}
	if _, err := s.FollowUpTask(t.Context(), rec.TeamID, &FollowUpInput{OldTaskID: childID}); !errors.Is(err, ErrTeamInvalidInput) {
		t.Fatalf("incomplete input = %v, want ErrTeamInvalidInput", err)
	}
	cur, _ := snapshotOf(t, s, rec.TeamID)
	if _, err := s.FollowUpTask(t.Context(), rec.TeamID, &FollowUpInput{
		ExpectedSeq: cur.LastSeq, OldTaskID: childID, CreatedEventID: "cap", By: FollowUpByAgent, Mode: FollowUpFresh,
		ProtectedSpec: []byte(followUpSpecJSON), MaxTeamAgents: 1,
	}); !errors.Is(err, ErrTeamAgentCapReached) {
		t.Fatalf("follow-up over the agent cap = %v, want ErrTeamAgentCapReached", err)
	}
}

func TestFollowUpTaskInFinalReviewTakesRevisionAndTaskInOneBatch(t *testing.T) {
	t.Parallel()
	s, teamID, root := followUpSeed(t)
	rec, tasks := snapshotOf(t, s, teamID)
	leadID, _ := roleTasksInTeam(t, tasks)
	// Settle the lead and enter final_review.
	if _, err := s.AppendTeamEvents(t.Context(), teamID, rec.LastSeq, []*AppendTeamEventInput{
		{EventID: "lead-end", TaskID: leadID, EventType: EventTaskEnded, Outcome: string(TaskStateCancelled)},
		{EventID: "to-fr", EventType: EventTeamFinalReview},
	}); err != nil {
		t.Fatalf("enter final_review: %v", err)
	}
	rec, _ = snapshotOf(t, s, teamID)
	if rec.State != TeamStateFinalReview {
		t.Fatalf("team state = %s, want final_review", rec.State)
	}
	in := &FollowUpInput{
		ExpectedSeq: rec.LastSeq, OldTaskID: root, CreatedEventID: "fu-fr", By: FollowUpByUser, Mode: FollowUpFresh,
		ProtectedSpec: []byte(followUpSpecJSON),
	}
	if _, followErr := s.FollowUpTask(t.Context(), teamID, in); !errors.Is(followErr, ErrTeamTransition) {
		t.Fatalf("follow-up in final_review without a revision = %v, want ErrTeamTransition", followErr)
	}
	in.Revision = &AppendTeamEventInput{EventID: "rev", EventType: EventTeamDecided, Outcome: outcomeRevision, ProtectedPayload: []byte(`{"reason":"fix it"}`)}
	res, err := s.FollowUpTask(t.Context(), teamID, in)
	if err != nil {
		t.Fatalf("FollowUpTask(final_review): %v", err)
	}
	after, _ := snapshotOf(t, s, teamID)
	if after.State != TeamStateActive || after.LastSeq != res.LastSeq || res.LastSeq != rec.LastSeq+2 {
		t.Fatalf("team after = (%s, seq %d), want active at %d", after.State, after.LastSeq, rec.LastSeq+2)
	}
}

func TestFollowUpSharesTheChannelThreadOfTheTaskItContinues(t *testing.T) {
	t.Parallel()
	for id, want := range map[string]string{
		"t":          "t",
		"t~r2":       "t",
		"t~f1":       "t",
		"t~f2~r1":    "t",
		"t~r1~f3":    "t",
		"t~r1~f3~r2": "t",
		"a~foo":      "a~foo",
	} {
		if got := ThreadRootTaskID(id); got != want {
			t.Errorf("ThreadRootTaskID(%q) = %q, want %q", id, got, want)
		}
	}
	s, teamID, root := followUpSeed(t)
	res, err := followUpOf(t, s, teamID, root, FollowUpByUser, "ch", 0)
	if err != nil {
		t.Fatal(err)
	}
	lines, err := s.TeamChannelMessages(t.Context(), teamID, TeamChannelPageQuery{ThreadRoots: []string{root}})
	if err != nil {
		t.Fatal(err)
	}
	var found bool
	for i := range lines {
		if lines[i].SourceSeq == res.LastSeq {
			found = true
			if lines[i].Kind != ChannelKindSend || lines[i].SenderKind != ChannelSenderFugue || lines[i].RecipientTaskID != res.NewTask.TaskID || lines[i].ThreadRoot != root {
				t.Fatalf("follow-up line = %+v, want a send line in thread %s to %s", lines[i], root, res.NewTask.TaskID)
			}
		}
	}
	if !found {
		t.Fatalf("no channel line for the follow-up in thread %s: %+v", root, lines)
	}
}
