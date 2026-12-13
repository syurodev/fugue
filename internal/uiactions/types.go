package uiactions

import (
	"context"
	"errors"
	"fmt"
	"time"
)

// FieldType is the kind of value a field takes. There is no secret type: a
// secret can never be registered (UIA-05).
type FieldType string

// The field types of agent-ui §3.1.
const (
	TypeText FieldType = "text"
	TypeInt  FieldType = "int"
	TypeEnum FieldType = "enum"
	TypeBool FieldType = "bool"
	TypePath FieldType = "path"
	TypeRef  FieldType = "ref"
)

// Limits of agent-ui §9.
const (
	// SessionLimit and WorkspaceLimit are the requests a session and a
	// workspace may make per RateWindow.
	SessionLimit   = 10
	WorkspaceLimit = 20
	// RateWindow is the sliding window of both limits.
	RateWindow = time.Minute
	// MuteDuration is how long a declined draft silences a screen for a session.
	MuteDuration = 10 * time.Minute

	// OpenedMemory is how long the item a session opened is remembered for a
	// later prefill of that screen.
	OpenedMemory = 10 * time.Minute
	// RequestTTL is how long a request stays valid after it is published.
	RequestTTL = 30 * time.Second
	// MaxDraftBytes is the sum of the value sizes of one draft.
	MaxDraftBytes = 8 << 10
	// MaxDraftFields is the number of fields of one draft.
	MaxDraftFields = 32
	// DefaultFieldBytes is the max_bytes of a field that declares none.
	DefaultFieldBytes = 1 << 10
	// MaxItemIDBytes bounds an item id.
	MaxItemIDBytes = 256
	// maxLabelRunes bounds the session label shown in the desktop banner.
	maxLabelRunes = 40
)

// Draft is what the agent sent: field name to value. A value is a string, a
// json.Number or a bool; anything else is refused.
type Draft map[string]any

// Snapshot is the saved item a module reads before the draft is validated:
// field name to the saved value. It carries no secret.
type Snapshot map[string]string

// ErrNotVisible is what an Item lookup returns for an item that does not
// exist or is not visible in the workspace; the two are never told apart.
var ErrNotVisible = errors.New("the item is not visible in this workspace")

// ErrNotResolved is what a Resolve returns for a reference that is not found,
// not visible or ambiguous; the three are never told apart.
var ErrNotResolved = errors.New("the reference does not resolve")

// Field is one field an agent may prefill. Validate is the module's own save
// rule and is pure; Resolve (refs only) is a read-only lookup in the workspace.
type Field struct {
	Name string
	Type FieldType
	// MaxBytes bounds the value after NFC-safe cleaning; zero means 1 KiB.
	MaxBytes int
	// Enum lists the accepted values of an enum field, matched exactly.
	Enum []string
	// Host marks a text field that holds a host name: ASCII or punycode only.
	Host bool
	// Min and Max bound an int field; both zero means any non-negative int.
	Min, Max int
	Validate func(value string) error
	Resolve  func(ctx context.Context, workspaceID, value string) error
}

// Screen is one screen an agent may open.
type Screen struct {
	// ID is "module.screen"; Module is its first part.
	ID     string
	Title  string
	Module string
	// ItemKind names the item the screen can open on; empty when it has none.
	ItemKind string
	Fields   []Field
	// NeedsVault makes a request answer vault_locked while the vault is
	// locked: the screen cannot validate or resolve anything then (UIA-22).
	NeedsVault bool
	// Item reads the saved item the host validates against; required when
	// ItemKind is set. It returns ErrNotVisible for an item outside the workspace.
	Item func(ctx context.Context, workspaceID, itemID string) (Snapshot, error)
	// DraftValidator checks fields against each other and against the saved
	// item (UIA-16). It is pure: it calls no service.
	DraftValidator func(draft map[string]string, saved Snapshot) error
}

// Code is the stable code of a refused request (agent-ui §5).
type Code string

// The refusal codes.
const (
	CodeUnknownScreen  Code = "unknown_screen"
	CodeUnknownField   Code = "unknown_field"
	CodeSecretField    Code = "secret_field"
	CodeInvalidValue   Code = "invalid_value"
	CodeTooLarge       Code = "too_large"
	CodeItemNotVisible Code = "item_not_visible"
	CodeRateLimited    Code = "rate_limited"
	CodeVaultLocked    Code = "vault_locked"
)

// Error is a refused request. It names a registered field at most and never
// repeats a value the agent sent.
type Error struct {
	Code  Code
	Field string
	// RetryAfter is set for rate_limited.
	RetryAfter time.Duration
}

func (e *Error) Error() string {
	if e.Field != "" {
		return fmt.Sprintf("%s: %s", e.Code, e.Field)
	}
	return string(e.Code)
}

// Status is the outcome of a request that was not refused.
type Status string

// The delivery results (agent-ui §6).
const (
	StatusDelivered Status = "delivered"
	StatusNoWindow  Status = "no_window"
	StatusDeclined  Status = "declined"
)

// Result is what a tool answers the agent.
type Result struct {
	Status    Status
	RequestID string
}

// Kind says whether a request opens a screen or prefills it.
type Kind string

// The request kinds.
const (
	KindOpen    Kind = "open"
	KindPrefill Kind = "prefill"
)

// Request is the event the desktop receives on the ui topic. Draft holds the
// cleaned values as text; the desktop treats every one as untrusted (UIA-08).
type Request struct {
	Kind         Kind              `json:"kind"`
	Screen       string            `json:"screen"`
	ItemID       string            `json:"item_id,omitempty"`
	Draft        map[string]string `json:"draft,omitempty"`
	SessionID    string            `json:"session_id"`
	SessionLabel string            `json:"session_label"`
	RequestID    string            `json:"request_id"`
	ExpiresAt    time.Time         `json:"expires_at"`
}

// AuditEntry is what the audit records of a request: names, never values and
// never paths (UIA-12).
type AuditEntry struct {
	SessionID   string
	WorkspaceID string
	Screen      string
	Kind        Kind
	Fields      []string
	Result      string
	At          time.Time
}
