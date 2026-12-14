package vendor

import (
	"time"

	"github.com/syurodev/fugue/internal/transcript"
)

// Update pairs the stored item with its next revision.
type Update struct {
	Before transcript.Item
	After  transcript.Item
}

// Init is the session initialization observation: identity, model, permission
// mode, and the vendor's slash command list.
type Init struct {
	Version        string
	SessionID      string
	Model          string
	PermissionMode string
	SlashCommands  []SlashCommand
}

// Partial is the live state of one assistant text or reasoning item, exposed as data so the
// session actor wires it to the transcript delta topic (transcript §5). ItemID
// is the id the item is recorded with and Text is everything streamed so far:
// adapters accumulate because only they know which fragments belong to one
// item and when that item is recorded. Tool input and tool output do not
// stream. Kind is the kind the item is recorded with (assistant_message or reasoning).
type Partial struct {
	ItemID string
	Kind   transcript.Kind
	Text   string
}

// UsageData is the turn usage the vendor reports.
type UsageData struct {
	InputTokens  int64
	OutputTokens int64
	CacheTokens  int64
	// ThoughtTokens is the reasoning share the vendor reports separately;
	// it is already inside OutputTokens, so it is never summed with it.
	ThoughtTokens int64 `json:",omitempty"`
	Cost          float64
}

// TurnEnd closes the active turn: outcome, failure code, usage and the
// credential expiry the CLI reported, if any.
type TurnEnd struct {
	TurnID      string
	Outcome     string
	FailureCode string
	// Failure is the adapter's classification of a failed turn for the
	// account; it never replaces FailureCode.
	Failure             FailureClass `json:",omitempty"`
	Usage               UsageData
	CredentialExpiresAt *time.Time
}

// Window is one quota window of a rate-limit observation.
type Window struct {
	// Name is the stable key of the window within its account.
	Name        string
	Utilization float64
	ResetsAt    time.Time
	Status      string
	// Group and Label are the vendor's display text for a vendor that groups
	// its windows (agy: a model group, and the window inside it). Untrusted:
	// the registry sanitizes and caps both, and neither is ever a key.
	Group string `json:",omitempty"`
	Label string `json:",omitempty"`
}

// RateLimit carries the rate-limit window data for the quota owner. Complete
// marks a full reading of the account's quota: windows it does not list are
// gone, unlike the one-window-at-a-time observations of a running session.
// Complete, Group and Label are omitted from JSON when empty, so the replay
// goldens of the vendors that never set them keep their recorded shape.
type RateLimit struct {
	Windows  []Window
	Complete bool `json:",omitempty"`
}

// ServerRequestKind distinguishes a relayed vendor confirmation from a relayed question.
type ServerRequestKind string

const (
	// ServerRequestConfirm is a relayed vendor approval request (`item/*/requestApproval`).
	ServerRequestConfirm ServerRequestKind = "confirm"
	// ServerRequestQuestion is a relayed vendor user-input question (`item/tool/requestUserInput`).
	ServerRequestQuestion ServerRequestKind = "question"
)

// ServerRequestQuestionOption is one selectable option in a relayed question.
type ServerRequestQuestionOption struct {
	Key         string
	Label       string
	Description string
}

// ServerRequestQuestionItem is one question in a relayed vendor question request.
type ServerRequestQuestionItem struct {
	ID       string
	Header   string
	Question string
	Options  []ServerRequestQuestionOption
	Secret   bool
	// MultiSelect lets the user choose several options (Claude AskUserQuestion).
	MultiSelect bool
}

// ServerRequestOption is one selectable choice in a relayed confirmation
// request when the vendor supplies structured options (`optionId`, `name`,
// `kind`).
type ServerRequestOption struct {
	ID   string `json:"id"`
	Name string `json:"name"`
	Kind string `json:"kind,omitempty"`
}

// ServerRequest describes a vendor server request that must be relayed verbatim
// through the interaction owner and answered via Session.Resolve.
type ServerRequest struct {
	RequestID string
	TurnID    string
	ItemID    string
	// WorkerID is the vendor-side worker the request came from, when the
	// vendor namespaces it. Display metadata only: never used to correlate or
	// answer the request. Empty for the vendor's own (coordinator) requests.
	WorkerID        string `json:",omitempty"`
	Method          string
	Kind            ServerRequestKind
	Summary         string
	Detail          string
	Options         []string
	OptionDetails   []ServerRequestOption       `json:",omitempty"`
	Questions       []ServerRequestQuestionItem `json:",omitempty"`
	QuestionOptions []ServerRequestQuestionOption
	AllowFreeText   bool
	ExpiresAt       time.Time
}

// ControlResponse is the vendor's answer to a control request the adapter
// itself sent, matched by RequestID (vendor-runtime §5.1). Adapters without a
// control channel never produce it.
type ControlResponse struct {
	RequestID string
	// Subtype is the vendor's outcome label: "success" or "error".
	Subtype string
	// Error carries the vendor's failure text for Subtype "error".
	Error string
}

// Activity is the live, non-durable state of a running turn: a short label
// (queued, requesting, a vendor status such as compacting), the thinking
// tokens the vendor reported so far, and any live subagent tally.
// All fields are zero when nothing is live.
type Activity struct {
	Name                 string
	ThinkingTokens       int64
	SubagentParentItemID string `json:",omitempty"`
	SubagentEvents       int    `json:",omitempty"`
	// BackgroundAgents counts the subagents still running detached from the
	// turn (FUG-238); unlike the rest it survives the turn's end.
	BackgroundAgents int `json:",omitempty"`
}

// Observation is everything one vendor event normalized into.
type Observation struct {
	Init          *Init
	Records       []transcript.Item
	Updates       []Update
	Partial       *Partial
	TurnEnd       *TurnEnd
	Quota         *RateLimit
	ServerRequest *ServerRequest
	// ControlResponse answers a control request the adapter sent; the session
	// routes it to the waiter that matches the request id.
	ControlResponse *ControlResponse
	// CancelledRequestID is the id of a server request the vendor withdrew
	// itself (Claude control_cancel_request): the host closes the pending
	// interaction for it and never answers it.
	CancelledRequestID string
	// PermissionMode is a permission mode the vendor reported as in effect: the
	// current mode of a Claude initialize answer, the new mode of its switch
	// answer, or a Codex turn that accepted a staged override.
	PermissionMode string
	// Title is a session title the vendor reported or the adapter obtained for
	// it, already passed through SanitizeTitle. Empty means no title change; a
	// new title replaces the stored one.
	Title string
	// Activity is the complete live state of the running turn after this
	// event, set only when it changed. It is never stored (vendor-runtime
	// §5.1.1); the zero value clears it.
	Activity *Activity
	// AuthFailed is set when the vendor reported its own sign-in failing (a
	// structured signal, never a guess from text): the host marks the account
	// as needing login, and the next successful check clears it.
	AuthFailed bool
	// Nested counts events with a parent_tool_use_id (subagent streams).
	Nested int
	// Subagent is the live nested-work tally under one Task tool call
	// (FUG-188): the Subagent item the nested events belong to and how many
	// have arrived so far. Transient like Activity; the transcript model keeps
	// nested events out of the item stream.
	Subagent *SubagentObservation
}

// AccountFailure is the classified failure the observation tells the account
// about: a reported sign-in failure, else the failure of a turn it ends.
func (o *Observation) AccountFailure() FailureClass {
	switch {
	case o.AuthFailed:
		return FailureAuth
	case o.TurnEnd != nil:
		return o.TurnEnd.Failure
	}
	return FailureNone
}

// SubagentObservation is the live progress of one running subagent: the
// parent Subagent item id and the count of nested events seen so far.
type SubagentObservation struct {
	ParentItemID string
	Events       int
}
