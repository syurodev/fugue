package claude

import (
	"context"

	"github.com/syurodev/fugue/internal/vendor"
)

var (
	_ vendor.ModelSwitcher      = (*Session)(nil)
	_ vendor.ContextUsageReader = (*Session)(nil)
	_ vendor.MCPController      = (*Session)(nil)
	_ vendor.TaskController     = (*Session)(nil)
)

// ReadContextUsage implements vendor.ContextUsageReader by delegating to ContextUsage.
func (s *Session) ReadContextUsage(ctx context.Context) (vendor.ContextUsage, error) {
	u, err := s.ContextUsage(ctx)
	if err != nil {
		return vendor.ContextUsage{}, err
	}
	cats := make([]vendor.ContextUsageCategory, 0, len(u.Categories))
	for _, c := range u.Categories {
		cats = append(cats, vendor.ContextUsageCategory{
			Name:     c.Name,
			Tokens:   c.Tokens,
			Deferred: c.Deferred,
		})
	}
	return vendor.ContextUsage{
		Model:              u.Model,
		UsedTokens:         u.UsedTokens,
		WindowTokens:       u.WindowTokens,
		Percentage:         u.Percentage,
		Categories:         cats,
		AutoCompactEnabled: u.AutoCompactEnabled,
		AutoCompactAt:      u.AutoCompactAt,
	}, nil
}

// ReadMCPStatus implements vendor.MCPController by delegating to McpStatus.
func (s *Session) ReadMCPStatus(ctx context.Context) ([]vendor.MCPServerStatus, error) {
	servers, err := s.McpStatus(ctx)
	if err != nil {
		return nil, err
	}
	out := make([]vendor.MCPServerStatus, 0, len(servers))
	for _, srv := range servers {
		out = append(out, vendor.MCPServerStatus{Name: srv.Name, Status: srv.Status})
	}
	return out, nil
}

// ReconnectMCP implements vendor.MCPController by delegating to McpReconnect.
func (s *Session) ReconnectMCP(ctx context.Context, name string) error {
	return s.McpReconnect(ctx, name)
}

// ToggleMCP implements vendor.MCPController by delegating to McpToggle.
func (s *Session) ToggleMCP(ctx context.Context, name string, enabled bool) error {
	return s.McpToggle(ctx, name, enabled)
}

// AuthenticateMCP implements vendor.MCPController by delegating to McpAuthenticate.
func (s *Session) AuthenticateMCP(ctx context.Context, name string) (vendor.MCPAuth, error) {
	auth, err := s.McpAuthenticate(ctx, name)
	if err != nil {
		return vendor.MCPAuth{}, err
	}
	return vendor.MCPAuth{
		AuthURL:          auth.AuthURL,
		CallbackExpected: auth.CallbackExpected,
	}, nil
}

// SubmitMCPOAuthCallbackURL implements vendor.MCPController by delegating to McpSubmitOAuthCallbackURL.
func (s *Session) SubmitMCPOAuthCallbackURL(ctx context.Context, name, callbackURL string) error {
	return s.McpSubmitOAuthCallbackURL(ctx, name, callbackURL)
}

// CancelQueuedTurn implements vendor.TaskController by delegating to InterruptCancelQueued.
func (s *Session) CancelQueuedTurn(ctx context.Context, turn vendor.TurnRef) (vendor.InterruptReceipt, error) {
	r, err := s.InterruptCancelQueued(ctx, turn)
	if err != nil {
		return vendor.InterruptReceipt{
			Cancelled:   r.Cancelled,
			StillQueued: r.StillQueued,
		}, err
	}
	return vendor.InterruptReceipt{
		Cancelled:   r.Cancelled,
		StillQueued: r.StillQueued,
	}, nil
}
