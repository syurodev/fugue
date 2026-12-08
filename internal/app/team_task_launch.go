package app

import "github.com/syurodev/fugue/internal/teams"

// taskLaunch is everything a child task needs to start, read before any
// effect so that a task that cannot start fails while still queued.
type taskLaunch struct {
	spec       teams.ProtectedTaskContent
	brief      string
	deps       []depSummary
	nonce      string
	retry      retryIntro
	req        taskSessionRequest
	repoDir    string
	repoID     string
	parentRef  string
	headCommit string
	// plan is the decided base and context files; it applies only to a task
	// that works in the workspace root repository (FUG-229). contextCopied
	// lists the files staged into the task worktree for the brief.
	plan          teamBasePlan
	contextCopied []string
}

// retryIntro carries the §5.4 retry facts the intro states (§6.7, F11.10a):
// the attempt number, the chain root and the previous attempt's failure code.
// The history itself is never copied into the intro; the agent reads it from
// its channel thread with fugue_team_read.
type retryIntro struct {
	attempt         int
	root            string
	prevCode        string
	fromAccount     string
	toAccount       string
	progressSummary string
	worktreeDiff    string
}

type quotaReassignPayload struct {
	FromAccount     string `json:"from_account,omitempty"`
	ToAccount       string `json:"to_account,omitempty"`
	ProgressSummary string `json:"progress_summary,omitempty"`
	WorktreeDiff    string `json:"worktree_diff,omitempty"`
}
