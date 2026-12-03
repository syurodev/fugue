package vendorstore

import "github.com/syurodev/fugue/internal/platform/errcode"

var (
	// ErrTeamNotFound indicates the requested team does not exist.
	ErrTeamNotFound = errcode.New(errcode.NotFound, "team not found")
	// ErrTeamExists indicates a team with that ID already exists.
	ErrTeamExists = errcode.New(errcode.AlreadyExists, "team already exists")
	// ErrTaskNotFound indicates the requested task does not exist in the team.
	ErrTaskNotFound = errcode.New(errcode.NotFound, "team task not found")
	// ErrTeamTransition indicates an invalid team or task state transition.
	ErrTeamTransition = errcode.New(errcode.FailedPrecondition, "invalid team or task state transition")
	// ErrTeamChildrenNotTerminal indicates a team_manager reported before all children reached terminal states.
	ErrTeamChildrenNotTerminal = errcode.New(errcode.FailedPrecondition, "team manager children are not terminal")
	// ErrTeamTasksUnsettled indicates a terminal team outcome was recorded while
	// tasks of the team are not all terminal (Q-84: settle tasks first; unknown
	// is not terminal).
	ErrTeamTasksUnsettled = errcode.New(errcode.FailedPrecondition, "team has unsettled tasks")
	// ErrTeamTerminal indicates a task event was attempted on a team whose state
	// is already terminal; the team ended, so nothing further is appended (Q-84).
	ErrTeamTerminal = errcode.New(errcode.FailedPrecondition, "team is terminal")
	// ErrTeamInvalidInput indicates malformed team creation or event input.
	ErrTeamInvalidInput = errcode.New(errcode.InvalidArgument, "invalid team or task input")
	// ErrTaskExists indicates an insertion named a task ID the team already
	// has (F11.2b: approved amendments really create their queued tasks).
	ErrTaskExists = errcode.New(errcode.AlreadyExists, "team task already exists")
	// ErrRetryLimitReached indicates a failed task already reached the two-retry
	// ceiling without user-approved amend (Q-126, OR-E16).
	ErrRetryLimitReached = errcode.New(errcode.FailedPrecondition, "task retry limit reached")
	// ErrTeamAgentCapReached indicates a team reached its non-lead agent limit
	// without user-approved amend (Q-149).
	ErrTeamAgentCapReached = errcode.New(errcode.FailedPrecondition, "team agent cap reached")
	// ErrFollowUpLimitReached indicates a follow-up chain already holds as many
	// follow-ups as an agent may start without a user-approved amend (§5.5).
	ErrFollowUpLimitReached = errcode.New(errcode.FailedPrecondition, "follow-up chain limit reached")
	// ErrTaskNotDone indicates a follow-up named a task that is not done.
	ErrTaskNotDone = errcode.New(errcode.TasksTaskNotDone, "the team task is not done")
	// ErrTimerNotArmed indicates an expected armed durable timer was already
	// fired, cancelled, or replaced by a newer generation.
	ErrTimerNotArmed = errcode.New(errcode.FailedPrecondition, "team timer is not armed")
)

// TeamState represents the durable lifecycle state of a team (§3.2).
type TeamState string

// Valid team lifecycle states persisted in team_records (§3.2).
const (
	TeamStateProposed    TeamState = "proposed"
	TeamStateActive      TeamState = "active"
	TeamStateFinalReview TeamState = "final_review"
	TeamStateDone        TeamState = "done"
	TeamStateCancelled   TeamState = "cancelled"
	TeamStateFailed      TeamState = "failed"
)

// TaskState represents the durable lifecycle state of a team task (§3.1).
type TaskState string

// Valid task lifecycle states persisted in team_tasks (§3.1).
const (
	TaskStateQueued      TaskState = "queued"
	TaskStateStarting    TaskState = "starting"
	TaskStateRunning     TaskState = "running"
	TaskStateAsking      TaskState = "asking"
	TaskStateChecking    TaskState = "checking"
	TaskStateReview      TaskState = "review"
	TaskStateIntegrating TaskState = "integrating"
	TaskStateDone        TaskState = "done"
	TaskStateFailed      TaskState = "failed"
	TaskStateStopped     TaskState = "stopped"
	TaskStateCancelled   TaskState = "cancelled"
	TaskStateUnknown     TaskState = "unknown"
)

// TeamRole identifies a task's OR-01 structural role in the team tree.
type TeamRole string

// Valid OR-01 structural team hierarchy roles.
const (
	RoleSolo        TeamRole = "solo"
	RoleLead        TeamRole = "lead"
	RoleTeamManager TeamRole = "team_manager"
	RoleMember      TeamRole = "member"
)

// TeamDeliverable defines the deliverable artifact enum (§4).
type TeamDeliverable string

// Allowed task deliverable types (§4).
const (
	DeliverableDiff   TeamDeliverable = "diff"
	DeliverableReport TeamDeliverable = "report"
	DeliverableBoth   TeamDeliverable = "both"
)

// TeamEventType enumerates the event names persisted in team_task_events (§3.1, §3.2).
type TeamEventType string

// Supported team and task event types persisted in team_task_events.
const (
	EventTeamProposed    TeamEventType = "TeamProposed"
	EventTeamStarted     TeamEventType = "TeamStarted"
	EventTeamFinalReview TeamEventType = "TeamFinalReview"
	// EventTeamAmended carries a §5.4 amendment of an active team in its
	// sealed payload; the transition (active → active) landed with F11.2b.
	EventTeamAmended TeamEventType = "TeamAmended"
	// EventTeamNoted records an append-only team note in its sealed payload (Q-130).
	EventTeamNoted TeamEventType = "TeamNoted"
	// EventTeamDeadlineReached records that the team deadline elapsed and new
	// dispatches are paused in waiting(team_deadline) (Q-149).
	EventTeamDeadlineReached TeamEventType = "TeamDeadlineReached"
	// EventTeamDeadlineExtended records a user-approved team deadline extension
	// clearing waiting(team_deadline) (Q-149).
	EventTeamDeadlineExtended TeamEventType = "TeamDeadlineExtended"
	// EventTeamUserPosted records one §6.7 user post (F11.10b, Q-178 A): the
	// sealed payload carries the target task and the text; the producing
	// transaction projects the channel line and enqueues the delegator's
	// informational mention. It changes no team state.
	EventTeamUserPosted TeamEventType = "TeamUserPosted"
	EventTeamDecided    TeamEventType = "TeamDecided"
	EventTeamEnded      TeamEventType = "TeamEnded"

	EventTaskCreated          TeamEventType = "TaskCreated"
	EventTaskAssigned         TeamEventType = "TaskAssigned"
	EventTaskStarted          TeamEventType = "TaskStarted"
	EventTaskQuestionAsked    TeamEventType = "TaskQuestionAsked"
	EventTaskQuestionAnswered TeamEventType = "TaskQuestionAnswered"
	EventTaskReported         TeamEventType = "TaskReported"
	EventTaskCheckCompleted   TeamEventType = "TaskCheckCompleted"
	EventTaskReviewed         TeamEventType = "TaskReviewed"
	EventTaskIntegrated       TeamEventType = "TaskIntegrated"
	EventTaskMarkedUnknown    TeamEventType = "TaskMarkedUnknown"
	EventTaskRecoveryDecided  TeamEventType = "TaskRecoveryDecided"
	EventTaskSuperseded       TeamEventType = "TaskSuperseded"
	// EventTaskStalled records a watchdog silence escalation without changing
	// the task's state (Q-150).
	EventTaskStalled TeamEventType = "TaskStalled"
	// EventTaskMessaged records one informational sibling send of §6.7 (Q-177
	// A, F11.10a): the sealed payload carries the target task and the message,
	// and the producing transaction enqueues the mailbox rows that deliver it.
	// It changes no task state, so the channel can project it as a `send` line.
	EventTaskMessaged TeamEventType = "TaskMessaged"
	// EventTaskApprovalRequested and EventTaskApprovalResolved record the
	// §6.7 approval reference lines (F11.10b, Q-178 A): the sealed payload
	// carries only the reference — request_id, tool name and, for resolved,
	// the outcome — never the request or answer content (interaction §7,
	// VR-05). They change no task state.
	EventTaskApprovalRequested TeamEventType = "TaskApprovalRequested"
	EventTaskApprovalResolved  TeamEventType = "TaskApprovalResolved"
	EventTaskEnded             TeamEventType = "TaskEnded"
	// EventTaskToolCalled records one tool call of a task's session for the
	// team events feed (FUG-164). The sealed payload carries only the
	// normalized tool name, never arguments or output. It changes no state.
	EventTaskToolCalled TeamEventType = "TaskToolCalled"
)

// Channel line kinds of §6.7 (F11.10a). Each tag names the kind of thing the
// line reports; the content itself stays sealed in the source event payload.
const (
	ChannelKindPlan     = "plan"
	ChannelKindDecision = "decision"
	ChannelKindTask     = "task"
	ChannelKindQuestion = "question"
	ChannelKindAnswer   = "answer"
	ChannelKindSend     = "send"
	ChannelKindNote     = "note"
	ChannelKindResult   = "result"
	ChannelKindFailed   = "failed"
	ChannelKindStall    = "stall"
	ChannelKindApproval = "approval"
	// The team events feed kinds (FUG-164) project as extra lines beside the
	// task and failed lines: retry opens an attempt, rate_limit is a failure
	// the vendor's limits caused, error is any other failure.
	ChannelKindRetry     = "retry"
	ChannelKindRateLimit = "rate_limit"
	ChannelKindError     = "error"
	// ChannelKindToolCall projects EventTaskToolCalled.
	ChannelKindToolCall = "tool_call"
)

// Channel sender kinds of §6.7: an agent by its task, the user, Fugue itself,
// or the watchdog.
const (
	ChannelSenderAgent    = "agent"
	ChannelSenderUser     = "user"
	ChannelSenderFugue    = "fugue"
	ChannelSenderWatchdog = "watchdog"
)

// TeamWaitingDeadline is the waiting_reason recorded when an active team's
// deadline expires and new task dispatches are paused (Q-149).
const TeamWaitingDeadline = "team_deadline"

// The TaskRecoveryDecided outcomes of §12 (Q-151). The cancel outcome on an
// unknown team_manager re-parents its live children to the lead when the
// event carries ReparentTo (Q-159 A).
const (
	RecoveryOutcomeResume   = "resume"
	RecoveryOutcomeKeepDiff = "keep_diff"
	RecoveryOutcomeCancel   = "cancel"
)

// TeamRecord is the metadata-only projection of a team_records row (INV-09).
type TeamRecord struct {
	TeamID        string
	WorkspaceID   string
	SessionID     string
	State         TeamState
	WaitingReason string
	LastSeq       int64
	TaskCount     int
	FailureCode   string
	CreatedAt     int64
	UpdatedAt     int64
	EndedAt       int64
}

// TaskRecord is the metadata-only projection of a team_tasks row (INV-09).
// Protected content (goal, context, write_scope, checks, output_schema) is stored sealed.
type TaskRecord struct {
	TaskID        string
	TeamID        string
	ParentTaskID  string
	HierarchyRole TeamRole
	CatalogRole   string
	Deliverable   TeamDeliverable
	DependsOn     []string
	Depth         int
	State         TaskState
	FailureCode   string
	// SessionID is the vendor session the task runs in, set by TaskAssigned
	// (F11.3a); empty while the task is queued.
	SessionID string
	// ExplicitStart marks a task the dispatcher never starts on its own: it
	// starts only through its delegator's call (Q-116, tasks of an amend).
	ExplicitStart bool
	// NoReportNudged records whether a completed turn without fugue_task_done
	// already triggered the one-time nudge (Q-131).
	NoReportNudged bool
	// Attempt is the 1-based attempt number in a retry chain (Q-126).
	Attempt int
	// RetryOf identifies the immediately superseded failed task ID, if any (Q-126).
	RetryOf string
	// ScopeBounces counts how many times write_scope bounced the task back to running (F11.5a).
	ScopeBounces int
	// FollowUpOf is the done task this one continues (orchestration §5.5). It is
	// a chain of its own, apart from RetryOf; empty for any other task.
	FollowUpOf string
	// FollowUpBy is who asked for the follow-up: FollowUpByAgent or FollowUpByUser.
	FollowUpBy string
	// FollowUpMode is the path the follow-up took, FollowUpResumed or
	// FollowUpFresh, and FollowUpReason is the fixed code of why a fresh agent
	// was needed (empty when resumed).
	FollowUpMode   string
	FollowUpReason string
	// WorktreePath is the worktree directory a resumed follow-up reuses from the
	// task it continues; empty means the path derives from the task ID.
	WorktreePath string
	LastEventSeq int64
	CreatedAt    int64
	UpdatedAt    int64
	EndedAt      int64
}

// Who asked for a follow-up and the path it took (orchestration §5.5).
const (
	FollowUpByAgent = "agent"
	FollowUpByUser  = "user"
	FollowUpResumed = "resumed"
	FollowUpFresh   = "fresh"
)

// NewTeamInput specifies a new team and its initial tasks created atomically.
// ProposedPayload, when present, is the sealed proposal plan the decide path
// re-validates edits against (F11.2b).
type NewTeamInput struct {
	TeamID          string
	WorkspaceID     string
	SessionID       string
	ProposedEventID string
	ProposedPayload []byte
	Tasks           []NewTaskInput
}

// NewTaskInput defines one initial task within NewTeamInput.
// ProtectedSpec must contain only the serialized protected TaskSpec payload
// and is sealed before storage; metadata fields are validated against INV-09.
type NewTaskInput struct {
	TaskID         string
	ParentTaskID   string
	HierarchyRole  TeamRole
	CatalogRole    string
	Deliverable    TeamDeliverable
	DependsOn      []string
	CreatedEventID string
	ProtectedSpec  []byte
	// ExplicitStart is set by the amend path (Q-116).
	ExplicitStart bool
}

// AppendTeamEventInput describes a single event to append to a team's sequence.
type AppendTeamEventInput struct {
	EventID          string
	TaskID           string
	EventType        TeamEventType
	Outcome          string
	FailureCode      string
	ProtectedPayload []byte
	// SessionID names the session of a TaskAssigned event; the projection
	// records it on the task row. It is empty for every other event.
	SessionID string
	// ReparentTo names the task that adopts the non-terminal children of the
	// TaskRecoveryDecided(cancel) target (§12: the lead takes over an unknown
	// team manager's running members, Q-159 A). Only that event on a
	// team_manager accepts it; every other event must leave it empty.
	ReparentTo string
	// ReaddressMailboxFrom names the recipient whose pending, unclaimed
	// mailbox rows move to the ReparentTo task in the same transaction
	// (F11.9: a cancelled manager's queued mail must reach the lead that
	// adopts its children). It must be the cancel target itself; rows a
	// batch already claimed are left alone so a delivery never duplicates.
	ReaddressMailboxFrom string
	// ReaddressMailboxKeep holds the message IDs that stay with
	// ReaddressMailboxFrom: rows the lead itself sent to the manager, judged
	// from their opened payloads before the append.
	ReaddressMailboxKeep []string
	// Mailbox rows are written in the same transaction as this event, keyed to
	// its sequence (Q-122); nil for events that produce no mail.
	Mailbox []MailboxEnqueueInput
	// ArmTimers arms durable team_timers rows in the same transaction as this event.
	ArmTimers []TeamTimerArmInput
	// FireTimer, when set, marks the matching armed timer as fired in the same
	// transaction as this event, failing with ErrTimerNotArmed if not armed.
	FireTimer *TeamTimerRef
}

// RecordedTeamEvent is a metadata view of one team_task_events row (INV-09).
type RecordedTeamEvent struct {
	TeamID      string
	Sequence    int64
	EventID     string
	TaskID      string
	EventType   TeamEventType
	Outcome     string
	FromState   string
	ToState     string
	FailureCode string
	HasPayload  bool
	CreatedAt   int64
}

// RecoveredTask reports one task moved to unknown by RecoverTeams (OR-15).
type RecoveredTask struct {
	TeamID        string
	TaskID        string
	PreviousState TaskState
	Sequence      int64
}

// TeamChannelMessage is the metadata view of one team_channel_messages row
// (INV-09, §6.7): the line's number, kind, thread, sender, recipient and the
// source event it projects. The content is only reachable by opening the
// sealed payload of SourceSeq.
type TeamChannelMessage struct {
	TeamID          string
	ChannelSeq      int64
	Kind            string
	ThreadRoot      string
	SenderKind      string
	SenderTaskID    string
	RecipientTaskID string
	SourceSeq       int64
	Bytes           int64
	CreatedAt       int64
}

// TeamChannelPageQuery scopes one channel read (§6.7 fugue_team_read).
// ThreadRoots limits the read to those threads (empty = every thread, the
// lead's whole-team read); GeneralOnly reads just the general channel; Before
// and Since bound the numbering as exclusive cursors; Limit caps the lines.
type TeamChannelPageQuery struct {
	ThreadRoots []string
	GeneralOnly bool
	Before      int64
	Since       int64
	Limit       int
}

// TaskOutcomeFailed is the TaskEnded outcome of a task that failed; the event
// carries the stable failure code (§3.1 failed(code)).
const TaskOutcomeFailed = outcomeFailed
