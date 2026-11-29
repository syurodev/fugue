package workitems

import "time"

const (
	// MaxSteps is the maximum number of checklist steps per work item (§4).
	MaxSteps = 100
	// MaxStepChars is the maximum length in runes of a single step's content (§4).
	MaxStepChars = 300
	// MaxNoteBytes is the maximum size of a work item's markdown note: 64 KiB (§4).
	MaxNoteBytes = 64 * 1024
	// MaxTitleChars is the maximum length in runes of a local work item title.
	MaxTitleChars = 500
	// DefaultListLimit is the default page size for ListWorkItems.
	DefaultListLimit = 200

	recordTypeItem     = "workitems.item"
	recordTypeSnapshot = "workitems.snapshot"
	recordTypeStep     = "workitems.step"
	recordTypeNote     = "workitems.note"
	recordKeyID        = "v1"
)

// Kind identifies whether a work item is backed by Jira or local to Fugue.
type Kind string

const (
	// KindJira identifies a work item backed by a Jira issue.
	KindJira Kind = "jira"
	// KindLocal identifies a Fugue-local work item.
	KindLocal Kind = "local"
)

// StatusCategory is the normalized three-state group used for grouping and filtering (§3).
type StatusCategory string

const (
	// StatusTodo represents work not yet started.
	StatusTodo StatusCategory = "todo"
	// StatusInProgress represents work currently underway.
	StatusInProgress StatusCategory = "in_progress"
	// StatusDone represents completed work.
	StatusDone StatusCategory = "done"
)

// SnapshotSource identifies how a Jira snapshot was obtained.
type SnapshotSource string

const (
	// SourceOAuth identifies a snapshot fetched via Jira OAuth.
	SourceOAuth SnapshotSource = "oauth"
	// SourceTranscript identifies a snapshot extracted from a vendor transcript.
	SourceTranscript SnapshotSource = "transcript"
)

// LinkTargetKind identifies the entity kind a work item is linked to.
type LinkTargetKind string

const (
	// TargetSession links a work item to a vendor session.
	TargetSession LinkTargetKind = "session"
	// TargetTeam links a work item to an orchestration team.
	TargetTeam LinkTargetKind = "team"
	// TargetBranch links a work item to a git branch.
	TargetBranch LinkTargetKind = "branch"
	// TargetPR links a work item to a pull request.
	TargetPR LinkTargetKind = "pr"
)

// LinkSource identifies what produced a link or dismissal (§5).
type LinkSource string

const (
	// LinkSourcePrompt comes from a user prompt in a session.
	LinkSourcePrompt LinkSource = "prompt"
	// LinkSourceMCPRead comes from a configured Jira MCP read tool call.
	LinkSourceMCPRead LinkSource = "mcp_read"
	// LinkSourceBranch comes from a workspace root branch name.
	LinkSourceBranch LinkSource = "branch"
	// LinkSourcePR comes from a PR title or head branch.
	LinkSourcePR LinkSource = "pr"
	// LinkSourceMention comes from an agent message or other tool output.
	LinkSourceMention LinkSource = "mention"
	// LinkSourceManual comes from an explicit user link or dismiss action.
	LinkSourceManual LinkSource = "manual"
	// LinkSourceTeamProposal comes from an approved team proposal.
	LinkSourceTeamProposal LinkSource = "team_proposal"
	// LinkSourceTeamTask comes from an approved team task.
	LinkSourceTeamTask LinkSource = "team_task"
)

// LinkState is the lifecycle state of a soft link (TH-04).
type LinkState string

const (
	// LinkStateLinked is an active soft link.
	LinkStateLinked LinkState = "linked"
	// LinkStateSuggested is an unconfirmed mention suggestion.
	LinkStateSuggested LinkState = "suggested"
	// LinkStateDismissed is a user-dismissed link that automation must not relink.
	LinkStateDismissed LinkState = "dismissed"
)

// WorkItem is the full view of a work item returned by GetWorkItem.
// When VaultLocked is true, sealed fields (Title, Snapshot, Step content, Note) are omitted.
type WorkItem struct {
	ItemID         string
	Kind           Kind
	ExternalKey    string
	ExternalSite   string
	BoardKey       string
	WorkspaceID    string
	StatusCategory StatusCategory
	ArchivedAt     *time.Time
	Revision       uint64
	CreatedAt      time.Time
	UpdatedAt      time.Time
	VaultLocked    bool

	Title    string
	Roots    []string
	Snapshot *Snapshot
	Links    []Link
	Steps    []Step
	Note     *Note
}

// Key returns the human-readable key for the item (ExternalKey for Jira, BoardKey for local).
func (w *WorkItem) Key() string {
	if w.Kind == KindJira {
		return w.ExternalKey
	}
	return w.BoardKey
}

// WorkItemSummary is the list representation of a work item.
// When VaultLocked is true, Title and Snapshot are omitted (TH-11, TH-E05).
type WorkItemSummary struct {
	ItemID         string
	Kind           Kind
	ExternalKey    string
	ExternalSite   string
	BoardKey       string
	WorkspaceID    string
	StatusCategory StatusCategory
	ArchivedAt     *time.Time
	Revision       uint64
	CreatedAt      time.Time
	UpdatedAt      time.Time
	VaultLocked    bool

	Title        string
	Snapshot     *Snapshot
	PullRequests []PullRequest
}

// Key returns the human-readable key for the item.
func (w *WorkItemSummary) Key() string {
	if w.Kind == KindJira {
		return w.ExternalKey
	}
	return w.BoardKey
}

// Snapshot holds the latest Jira snapshot for a Jira work item.
type Snapshot struct {
	Source         SnapshotSource
	StatusName     string
	StatusCategory StatusCategory
	FetchedAt      time.Time
	Title          string
	Assignee       string
	Fields         map[string]string
}

// Link is a soft many-to-many link between a work item and a session, team, branch, or PR.
type Link struct {
	LinkID     string
	ItemID     string
	TargetKind LinkTargetKind
	TargetRef  string
	Source     LinkSource
	State      LinkState
	FirstAt    time.Time
	LastAt     time.Time
}

// Step is a single user checklist item on a work item.
type Step struct {
	StepID   string
	Position int
	Done     bool
	Content  string
}

// StepInput describes a step when replacing a work item's checklist.
type StepInput struct {
	StepID  string
	Done    bool
	Content string
}

// Note holds the markdown note attached to a work item.
type Note struct {
	Revision uint64
	Markdown string
}

// Board holds the per-workspace local key sequence state.
type Board struct {
	WorkspaceID string
	KeyPrefix   string
	NextNumber  int64
	Revision    uint64
}

// CreateLocalInput is the input to CreateLocalItem.
type CreateLocalInput struct {
	WorkspaceID       string
	WorkspaceName     string
	KeyPrefixOverride string
	Title             string
	StatusCategory    StatusCategory
}

// ListView selects the scope of ListWorkItems (TH-07).
type ListView string

const (
	// ViewAll returns all matching work items.
	ViewAll ListView = "all"
	// ViewMine returns items with at least one linked link plus local items.
	ViewMine ListView = "mine"
)

// ListFilter filters ListWorkItems.
type ListFilter struct {
	WorkspaceID     string
	IncludeArchived bool
	StatusCategory  StatusCategory
	View            ListView
	Cursor          string
	Limit           int
}

// ListPage is one page of ListWorkItemsPage results.
type ListPage struct {
	Items      []WorkItemSummary
	NextCursor string
}

// LinkInput is the input to LinkItem.
type LinkInput struct {
	ItemID     string
	TargetKind LinkTargetKind
	TargetRef  string
	Source     LinkSource
	State      LinkState
}

// DismissInput is the input to DismissLink.
type DismissInput struct {
	ItemID     string
	TargetKind LinkTargetKind
	TargetRef  string
}

// JiraConfig mirrors the validated [workitems.jira] configuration (§7).
type JiraConfig struct {
	Sites    []string
	Projects []string
	MineJQL  string
	Fields   []string
	MCPTools []MCPToolConfig
}

// MCPToolConfig maps a configured Jira MCP read tool to its key input field.
type MCPToolConfig struct {
	Match    string
	KeyInput string
}
