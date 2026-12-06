package vendor

import "context"

// ContextUsageCategory is one row of a session's /context token breakdown.
type ContextUsageCategory struct {
	Name     string
	Tokens   int64
	Deferred bool
}

// ContextUsage is the /context breakdown reported by a running session.
type ContextUsage struct {
	Model              string
	UsedTokens         int64
	WindowTokens       int64
	Percentage         float64
	Categories         []ContextUsageCategory
	AutoCompactEnabled bool
	AutoCompactAt      int64
}

// MCPServerStatus is one MCP server's name and connection state in a running session.
type MCPServerStatus struct {
	Name   string
	Status string
}

// MCPAuth is the OAuth login initiation result for an MCP server.
// AuthURL is untrusted vendor data and must never be logged.
type MCPAuth struct {
	AuthURL          string
	CallbackExpected bool
}

// InterruptReceipt reports which queued messages were cancelled vs kept on an
// interrupt-with-cancel-queued call.
type InterruptReceipt struct {
	Cancelled   []string
	StillQueued []string
}

// ModelSwitcher is implemented by sessions that can switch models mid-session.
type ModelSwitcher interface {
	SetModel(ctx context.Context, model string) error
}

// ContextUsageReader is implemented by sessions that report live /context token usage.
type ContextUsageReader interface {
	ReadContextUsage(ctx context.Context) (ContextUsage, error)
}

// MCPController is implemented by sessions that support live MCP server controls.
type MCPController interface {
	ReadMCPStatus(ctx context.Context) ([]MCPServerStatus, error)
	ReconnectMCP(ctx context.Context, name string) error
	ToggleMCP(ctx context.Context, name string, enabled bool) error
	AuthenticateMCP(ctx context.Context, name string) (MCPAuth, error)
	SubmitMCPOAuthCallbackURL(ctx context.Context, name, callbackURL string) error
}

// TaskController is implemented by sessions that support background task and queue controls.
type TaskController interface {
	StopTask(ctx context.Context, taskID string) error
	BackgroundTask(ctx context.Context, toolUseID string) (bool, error)
	CancelQueuedTurn(ctx context.Context, turn TurnRef) (InterruptReceipt, error)
}
