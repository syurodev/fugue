package transcript

import (
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Kind identifies a neutral transcript item.
type Kind string

// Item kinds understood by the transcript model.
const (
	UserMessage      Kind = "user_message"
	AssistantMessage Kind = "assistant_message"
	Reasoning        Kind = "reasoning"
	ToolCall         Kind = "tool_call"
	FileChange       Kind = "file_change"
	Approval         Kind = "approval"
	Plan             Kind = "plan"
	Subagent         Kind = "subagent"
	Command          Kind = "command"
	TeamProposal     Kind = "team_proposal"
	TaskLink         Kind = "task_link"
	Usage            Kind = "usage"
	Quota            Kind = "quota"
	Notice           Kind = "notice"
	TurnDiff         Kind = "turn_diff"
)

type (
	// UserMessageMetadata contains the UserMessage metadata described in transcript §3.
	UserMessageMetadata struct{ Origin string }
	// UserMessageContent contains the UserMessage protected content described in transcript §3.
	UserMessageContent struct {
		Text        string
		Attachments []string
	}
)

type (
	// AssistantMessageMetadata contains the AssistantMessage metadata described in transcript §3.
	AssistantMessageMetadata struct {
		ModelID string
		// TaskID links a subagent's child message to its parent subagent item.
		// omitempty keeps lead-only replays byte-identical to existing goldens.
		TaskID string `json:",omitempty"`
	}
	// AssistantMessageContent contains the AssistantMessage protected content described in transcript §3.
	AssistantMessageContent struct{ Text string }
	// ReasoningMetadata contains the Reasoning metadata described in transcript §3.
	ReasoningMetadata struct {
		Status string
		// TaskID links a subagent's child reasoning to its parent subagent item.
		TaskID string `json:",omitempty"`
	}
	// ReasoningContent contains the Reasoning protected content described in transcript §3.
	ReasoningContent struct{ Text string }
	// ToolCallMetadata contains the ToolCall metadata described in transcript §3.
	ToolCallMetadata struct {
		ToolName, Status string
		ExitCode         *int
		Duration         time.Duration
		// WorkerID is the vendor worker UUID that raised the call, for display.
		// omitempty keeps coordinator-only replays byte-identical to existing goldens.
		WorkerID string `json:",omitempty"`
		// TaskID links a subagent's child tool call to its parent subagent item.
		TaskID string `json:",omitempty"`
		// Resumes is the id of the ended subagent item this SendMessage call brought back (FUG-592).
		Resumes string `json:",omitempty"`
	}
)

type (
	// ToolCallContent contains the ToolCall protected content described in transcript §3.
	ToolCallContent struct{ Title, Input, Output string }
	// FileChangeMetadata contains the FileChange metadata described in transcript §3.
	FileChangeMetadata struct {
		Change         string
		Added, Removed int
		// TaskID links a subagent's child file change to its parent subagent item.
		TaskID string `json:",omitempty"`
	}
)

type (
	// FileChangeContent contains the FileChange protected content described in transcript §3.
	FileChangeContent struct{ Path, OldPath, Diff string }
	// ApprovalMetadata contains the Approval metadata described in transcript §3.
	ApprovalMetadata struct{ RequestType, Decision, Decider, Receipt string }
	// ApprovalContent contains the Approval protected content described in transcript §3.
	ApprovalContent struct{ Request string }
	// PlanMetadata contains the Plan metadata described in transcript §3.
	PlanMetadata struct{ Steps, Current int }
	// PlanContent contains the Plan protected content described in transcript §3.
	PlanContent struct{ Steps []string }
	// SubagentMetadata contains the Subagent metadata described in transcript §3.
	// TaskID is the vendor's background-task id (the handle a stop control
	// needs), Steps the tool calls the subagent made so far, ToolName the name
	// of the latest one and Duration its running time; Background marks a
	// subagent that runs detached from the lead's turn. ModelID is the id of the
	// model the vendor reported on the subagent's own frames, empty until then.
	SubagentMetadata struct {
		Status     string
		TaskID     string
		ToolName   string
		Steps      int
		Duration   time.Duration
		Background bool
		ModelID    string `json:",omitempty"`
	}
	// SubagentContent contains the Subagent protected content described in transcript §3.
	SubagentContent struct{ Name, Description, Result string }
	// CommandMetadata contains the Command metadata described in transcript §3.
	CommandMetadata struct{ Source string }
	// CommandContent contains the Command protected content described in transcript §3.
	CommandContent struct {
		Name string
		Args []string
	}
)

// TeamProposalMetadata contains the proposal identifiers and decision.
type TeamProposalMetadata struct {
	ProposalID string
	Agents     int
	Decision   string
}
type (
	// TeamProposalContent contains the TeamProposal protected content described in transcript §3.
	TeamProposalContent struct{ Plan string }
	// TaskLinkMetadata contains the TaskLink metadata described in transcript §3.
	TaskLinkMetadata struct{ TaskID, AgentID, Status string }
	// TaskLinkContent contains the TaskLink protected content described in transcript §3.
	TaskLinkContent struct{ Summary string }
	// UsageMetadata contains the Usage metadata described in transcript §3.
	UsageMetadata struct {
		InputTokens, OutputTokens, CacheTokens int64
		Cost                                   float64
	}
)

type (
	// UsageContent contains the Usage protected content described in transcript §3.
	UsageContent struct{}
	// QuotaMetadata contains the Quota metadata described in transcript §3.
	QuotaMetadata struct {
		AccountID, Window string
		Used              float64
		ResetsAt          time.Time
	}
)

type (
	// QuotaContent contains the Quota protected content described in transcript §3.
	QuotaContent struct{}
	// NoticeMetadata contains the Notice metadata described in transcript §3.
	// Findings and Files are counts for a possible_secret notice, and
	// ScanIncomplete marks a scan that stopped before covering every added line
	// (git-guard §3.3); none of them carries content.
	NoticeMetadata struct {
		Level, Code string
		// omitempty keeps every other notice serialized as before the scan
		// fields existed (the vendor replay goldens).
		Findings       int  `json:",omitempty"`
		Files          int  `json:",omitempty"`
		ScanIncomplete bool `json:",omitempty"`
	}
	// NoticeContent contains the Notice protected content described in transcript §3.
	// A hook notice (code "hook", transcript TR-06 v0.5) also carries the hook's
	// name, event and outcome and its exit code, with the hook's output in Text;
	// the fields are omitted for every other notice, so those stay serialized as
	// before.
	NoticeContent struct {
		Text     string
		Hook     string `json:",omitempty"`
		Event    string `json:",omitempty"`
		Outcome  string `json:",omitempty"`
		ExitCode *int   `json:",omitempty"`
		// Link is the untrusted https address of a code_change_published
		// notice (FUG-217); the client opens it only after its own check.
		Link string `json:",omitempty"`
	}
)

// NoticePossibleSecret is the notice code of the end-of-turn secret scan
// (git-guard §3.3).
const NoticePossibleSecret = "possible_secret"

// NoticeHook is the notice code of a vendor hook run (transcript TR-06 v0.5).
const NoticeHook = "hook"

// HookOutcomeUnknown is the outcome of a hook that started and never answered.
const HookOutcomeUnknown = "unknown"

// Turn diff statuses (git-guard §3.2).
const (
	TurnDiffComplete    = "complete"
	TurnDiffPartial     = "partial"
	TurnDiffUnavailable = "unavailable"
	TurnDiffExpired     = "expired"
)

type (
	// TurnDiffMetadata contains the TurnDiff metadata described in transcript §3:
	// the status, file counts by change kind, line counts and the overlap flag.
	TurnDiffMetadata struct {
		Status                                  string
		FilesAdded, FilesModified, FilesDeleted int
		FilesRenamed, LinesAdded, LinesRemoved  int
		Overlapped                              bool
	}
	// TurnDiffFile is one changed path of a turn with its change kind and line
	// counts; both counts are -1 for a binary file.
	TurnDiffFile struct {
		Path, Change   string
		Added, Removed int
	}
	// TurnDiffContent contains the TurnDiff protected content described in
	// transcript §3. Skipped counts the files a partial snapshot left out.
	TurnDiffContent struct {
		Files   []TurnDiffFile
		Skipped int
	}
)

// Item contains stable identity, metadata and protected content.
type Item struct {
	ID, SessionID, TurnID                string
	Kind                                 Kind
	Seq, Revision                        uint64
	CreatedAt, UpdatedAt                 time.Time
	RawRef                               string
	ContentTruncated, RawTruncated       bool
	ContentOriginalSize, RawOriginalSize int
	Metadata                             Metadata
	Content                              Content
}

// UnsupportedEvent retains an unrecognized event as a notice.
func UnsupportedEvent(id, sessionID, turnID, rawRef string) Item {
	return Item{ID: id, SessionID: sessionID, TurnID: turnID, Kind: Notice, RawRef: rawRef, Metadata: NoticeMetadata{Level: "info", Code: "unsupported_event"}, Content: NoticeContent{}}
}

func valid(value string, choices ...string) bool {
	for _, c := range choices {
		if c == value {
			return true
		}
	}
	return false
}

// Validate rejects unknown kinds and invalid metadata.
func (i *Item) Validate() error {
	if i.Metadata == nil || i.Metadata.transcriptMetadata() != i.Kind || (i.Content != nil && i.Content.transcriptContent() != i.Kind) || !validMetadata(i.Metadata) || !i.validCommon() {
		return errcode.New(errcode.InvalidArgument, "invalid transcript kind or metadata")
	}
	return nil
}

func (i *Item) validCommon() bool {
	return i.ID != "" && i.SessionID != "" && i.ContentOriginalSize >= 0 && i.RawOriginalSize >= 0 && i.ContentTruncated == (i.ContentOriginalSize > 0) && i.RawTruncated == (i.RawOriginalSize > 0)
}

// ValidateUpdate checks stable identity and advancing revision.
func ValidateUpdate(old, next *Item) error {
	if old.ID != next.ID || old.Kind != next.Kind || old.SessionID != next.SessionID || old.TurnID != next.TurnID || next.Revision <= old.Revision {
		return errcode.New(errcode.InvalidArgument, "invalid transcript update")
	}
	return next.Validate()
}

// Metadata restricts metadata to the allowlisted item types.
type (
	Metadata interface {
		transcriptMetadata() Kind
	}
	// Content restricts protected content to transcript content types.
	Content interface{ transcriptContent() Kind }
)

func (UserMessageMetadata) transcriptMetadata() Kind { return UserMessage }
func (UserMessageContent) transcriptContent() Kind   { return UserMessage }

func (AssistantMessageMetadata) transcriptMetadata() Kind { return AssistantMessage }
func (AssistantMessageContent) transcriptContent() Kind   { return AssistantMessage }

func (ReasoningMetadata) transcriptMetadata() Kind { return Reasoning }
func (ReasoningContent) transcriptContent() Kind   { return Reasoning }

func (ToolCallMetadata) transcriptMetadata() Kind { return ToolCall }
func (ToolCallContent) transcriptContent() Kind   { return ToolCall }

func (FileChangeMetadata) transcriptMetadata() Kind { return FileChange }
func (FileChangeContent) transcriptContent() Kind   { return FileChange }

func (ApprovalMetadata) transcriptMetadata() Kind { return Approval }
func (ApprovalContent) transcriptContent() Kind   { return Approval }

func (PlanMetadata) transcriptMetadata() Kind { return Plan }
func (PlanContent) transcriptContent() Kind   { return Plan }

func (SubagentMetadata) transcriptMetadata() Kind { return Subagent }
func (SubagentContent) transcriptContent() Kind   { return Subagent }

func (CommandMetadata) transcriptMetadata() Kind { return Command }
func (CommandContent) transcriptContent() Kind   { return Command }

func (TeamProposalMetadata) transcriptMetadata() Kind { return TeamProposal }
func (TeamProposalContent) transcriptContent() Kind   { return TeamProposal }

func (TaskLinkMetadata) transcriptMetadata() Kind { return TaskLink }
func (TaskLinkContent) transcriptContent() Kind   { return TaskLink }

func (UsageMetadata) transcriptMetadata() Kind { return Usage }
func (UsageContent) transcriptContent() Kind   { return Usage }

func (QuotaMetadata) transcriptMetadata() Kind { return Quota }
func (QuotaContent) transcriptContent() Kind   { return Quota }

func (TurnDiffMetadata) transcriptMetadata() Kind { return TurnDiff }
func (TurnDiffContent) transcriptContent() Kind   { return TurnDiff }

func (NoticeMetadata) transcriptMetadata() Kind { return Notice }
func (NoticeContent) transcriptContent() Kind   { return Notice }

func validMetadata(m Metadata) bool {
	switch v := m.(type) {
	case UserMessageMetadata:
		return valid(v.Origin, "user", "lead", "fugue")
	case AssistantMessageMetadata, PlanMetadata, UsageMetadata, QuotaMetadata:
		return true
	case ReasoningMetadata:
		return valid(v.Status, "plain", "summary", "redacted")
	case ToolCallMetadata:
		return valid(v.Status, "pending", "running", "succeeded", "failed", "denied", "unknown")
	case FileChangeMetadata:
		return valid(v.Change, "add", "modify", "delete", "rename")
	case ApprovalMetadata:
		return v.Decider == "" || valid(v.Decider, "user", "policy", "lead")
	default:
		return validMetadataRest(m)
	}
}

func validMetadataRest(m Metadata) bool {
	switch v := m.(type) {
	case SubagentMetadata:
		return valid(v.Status, "pending", "running", "succeeded", "failed", "cancelled", "unknown")
	case CommandMetadata:
		return valid(v.Source, "vendor", "fugue")
	case TeamProposalMetadata:
		return valid(v.Decision, "pending", "approved", "approved_edited", "solo", "rejected")
	case TaskLinkMetadata:
		return valid(v.Status, "queued", "starting", "running", "asking", "checking", "review", "integrating", "done", "failed", "stopped", "cancelled", "unknown")
	case NoticeMetadata:
		return valid(v.Level, "info", "warning", "error") && v.Findings >= 0 && v.Files >= 0
	case TurnDiffMetadata:
		return valid(v.Status, TurnDiffComplete, TurnDiffPartial, TurnDiffUnavailable, TurnDiffExpired)
	default:
		return false
	}
}
