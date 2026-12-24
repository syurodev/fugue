package app

import (
	"context"
	"strconv"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	vendorMCPReconnectLimit = 35 * time.Second
	vendorMCPAuthLimit      = 20 * time.Second
)

// SetVendorSessionModel is one SetSessionModel command.
type SetVendorSessionModel struct{ CommandID, SessionID, Model string }

// VendorMCPNameCommand is a ReconnectSessionMcp or AuthenticateSessionMcp command.
type VendorMCPNameCommand struct{ CommandID, SessionID, Name string }

// VendorMCPToggleCommand is a ToggleSessionMcp command.
type VendorMCPToggleCommand struct {
	CommandID, SessionID, Name string
	Enabled                    bool
}

// VendorMCPCallbackCommand is a SubmitSessionMcpOAuthCallback command.
// CallbackURL is secret-bearing and must never be logged or echoed.
type VendorMCPCallbackCommand struct{ CommandID, SessionID, Name, CallbackURL string }

// VendorTaskCommand is a StopSessionTask command.
type VendorTaskCommand struct{ CommandID, SessionID, TaskID string }

// VendorBackgroundTaskCommand is a BackgroundSessionTask command.
type VendorBackgroundTaskCommand struct{ CommandID, SessionID, ToolUseID string }

// VendorContextUsage is the Host API view of /context usage.
type VendorContextUsage = vendor.ContextUsage

// VendorContextUsageCategory is one category in VendorContextUsage.
type VendorContextUsageCategory = vendor.ContextUsageCategory

// VendorMCPServerStatus is one MCP server status entry.
type VendorMCPServerStatus = vendor.MCPServerStatus

// VendorMCPAuth is the OAuth initiation result. AuthURL must never be logged.
type VendorMCPAuth = vendor.MCPAuth

// VendorInterruptReceipt is the result of CancelSessionQueued.
type VendorInterruptReceipt = vendor.InterruptReceipt

func capabilityOf(ad vendor.Adapter) vendor.Capability {
	if direct, ok := ad.(interface{ Capability() vendor.Capability }); ok {
		return direct.Capability()
	}
	return vendor.Capability{}
}

func (s *VendorService) checkSessionCapability(ctx context.Context, principal, sessionID string, supported func(*vendor.Capability) bool) error {
	_, err := s.sessionCapability(ctx, principal, sessionID, supported)
	return err
}

// sessionCapability is checkSessionCapability that also returns the capability
// it checked, for a caller that tests more than one flag of it.
func (s *VendorService) sessionCapability(ctx context.Context, principal, sessionID string, supported func(*vendor.Capability) bool) (vendor.Capability, error) {
	if err := authorizeVendor(principal); err != nil {
		return vendor.Capability{}, err
	}
	info, err := s.store.Snapshot(ctx, sessionID)
	if err != nil {
		return vendor.Capability{}, publicVendorError(err)
	}
	adapter, err := s.adapterFor(info.Vendor)
	if err != nil {
		return vendor.Capability{}, err
	}
	cap := capabilityOf(adapter)
	if !supported(&cap) {
		return vendor.Capability{}, errcode.New(errcode.VendorUnsupported, "the vendor does not support this operation")
	}
	return cap, nil
}

func runCapableVoid(s *VendorService, ctx context.Context, principal, sessionID, commandID string, limit time.Duration,
	supported func(*vendor.Capability) bool, canonical []string, fn func(context.Context) error,
) error {
	if err := s.checkSessionCapability(ctx, principal, sessionID, supported); err != nil {
		return err
	}
	_, done, err := s.ops.run(ctx, commandID, canonical, limit, func(opCtx context.Context) (VendorSessionView, error) {
		if err := s.requireUnlocked(); err != nil {
			return VendorSessionView{}, err
		}
		return VendorSessionView{}, publicVendorError(fn(opCtx))
	})
	if err != nil {
		return err
	}
	if !done {
		return errcode.New(errcode.DeadlineExceeded, "the vendor operation is still running; retry with the same command_id")
	}
	return nil
}

func runCapableExtra[T any](s *VendorService, ctx context.Context, principal, sessionID, commandID string, limit time.Duration,
	supported func(*vendor.Capability) bool, canonical []string, fn func(context.Context) (T, error),
) (T, error) {
	return awaitCapable(s, ctx, principal, sessionID, commandID, limit, limit, supported, canonical, fn)
}

// awaitCapable is runCapableExtra with the caller's wait apart from the bound
// of the operation (see vendorOps.await).
func awaitCapable[T any](s *VendorService, ctx context.Context, principal, sessionID, commandID string, wait, limit time.Duration,
	supported func(*vendor.Capability) bool, canonical []string, fn func(context.Context) (T, error),
) (T, error) {
	var zero T
	if err := s.checkSessionCapability(ctx, principal, sessionID, supported); err != nil {
		return zero, err
	}
	_, extra, done, err := s.ops.await(ctx, commandID, canonical, wait, limit, func(opCtx context.Context) (VendorSessionView, any, error) {
		if err := s.requireUnlocked(); err != nil {
			return VendorSessionView{}, nil, err
		}
		res, fnErr := fn(opCtx)
		return VendorSessionView{}, res, publicVendorError(fnErr)
	})
	if err != nil {
		return zero, err
	}
	if !done {
		return zero, errcode.New(errcode.DeadlineExceeded, "the vendor operation is still running; retry with the same command_id")
	}
	typed, ok := extra.(T)
	if !ok {
		return zero, errcode.New(errcode.Internal, "unexpected vendor control result")
	}
	return typed, nil
}

func capLiveModel(c *vendor.Capability) bool    { return c.LiveModelSwitch }
func capContextUsage(c *vendor.Capability) bool { return c.ContextUsage }
func capLiveMCP(c *vendor.Capability) bool      { return c.LiveMCPControl }
func capTasks(c *vendor.Capability) bool        { return c.BackgroundTaskControl }

// SetModel switches the model of a running vendor session.
func (s *VendorService) SetModel(ctx context.Context, principal string, cmd *SetVendorSessionModel) (VendorSessionView, error) {
	if err := s.checkSessionCapability(ctx, principal, cmd.SessionID, capLiveModel); err != nil {
		return VendorSessionView{}, err
	}
	canonical := []string{"set_model", cmd.SessionID, cmd.Model}
	return s.runForView(ctx, cmd.CommandID, canonical, VendorSwitchLimit, func(opCtx context.Context) (VendorSessionView, error) {
		if err := s.requireUnlocked(); err != nil {
			return VendorSessionView{}, err
		}
		if err := s.sessions.SetModel(opCtx, cmd.SessionID, cmd.Model); err != nil {
			return VendorSessionView{}, publicVendorError(err)
		}
		s.resetEffortForModel(opCtx, principal, cmd.SessionID, cmd.Model)
		return s.view(opCtx, cmd.SessionID)
	})
}

// ContextUsage returns the /context breakdown for a running session.
func (s *VendorService) ContextUsage(ctx context.Context, principal, sessionID string) (VendorContextUsage, error) {
	if err := s.checkSessionCapability(ctx, principal, sessionID, capContextUsage); err != nil {
		return VendorContextUsage{}, err
	}
	if err := s.requireUnlocked(); err != nil {
		return VendorContextUsage{}, err
	}
	opCtx, cancel := context.WithTimeout(ctx, VendorUnaryLimit)
	defer cancel()
	usage, err := s.sessions.ContextUsage(opCtx, sessionID)
	if err != nil {
		return VendorContextUsage{}, publicVendorError(err)
	}
	return usage, nil
}

// MCPStatus returns the MCP server statuses for a running session.
func (s *VendorService) MCPStatus(ctx context.Context, principal, sessionID string) ([]VendorMCPServerStatus, error) {
	if err := s.checkSessionCapability(ctx, principal, sessionID, capLiveMCP); err != nil {
		return nil, err
	}
	if err := s.requireUnlocked(); err != nil {
		return nil, err
	}
	opCtx, cancel := context.WithTimeout(ctx, VendorUnaryLimit)
	defer cancel()
	servers, err := s.sessions.MCPStatus(opCtx, sessionID)
	if err != nil {
		return nil, publicVendorError(err)
	}
	return servers, nil
}

// ReconnectMCP reconnects an MCP server on a running session.
func (s *VendorService) ReconnectMCP(ctx context.Context, principal string, cmd *VendorMCPNameCommand) error {
	return runCapableVoid(s, ctx, principal, cmd.SessionID, cmd.CommandID, vendorMCPReconnectLimit, capLiveMCP,
		[]string{"mcp_reconnect", cmd.SessionID, cmd.Name},
		func(opCtx context.Context) error { return s.sessions.ReconnectMCP(opCtx, cmd.SessionID, cmd.Name) })
}

// ToggleMCP enables or disables an MCP server on a running session.
func (s *VendorService) ToggleMCP(ctx context.Context, principal string, cmd *VendorMCPToggleCommand) error {
	return runCapableVoid(s, ctx, principal, cmd.SessionID, cmd.CommandID, VendorUnaryLimit, capLiveMCP,
		[]string{"mcp_toggle", cmd.SessionID, cmd.Name, strconv.FormatBool(cmd.Enabled)},
		func(opCtx context.Context) error {
			return s.sessions.ToggleMCP(opCtx, cmd.SessionID, cmd.Name, cmd.Enabled)
		})
}

// AuthenticateMCP starts OAuth login for an MCP server on a running session.
func (s *VendorService) AuthenticateMCP(ctx context.Context, principal string, cmd *VendorMCPNameCommand) (VendorMCPAuth, error) {
	return runCapableExtra(s, ctx, principal, cmd.SessionID, cmd.CommandID, vendorMCPAuthLimit, capLiveMCP,
		[]string{"mcp_authenticate", cmd.SessionID, cmd.Name},
		func(opCtx context.Context) (VendorMCPAuth, error) {
			return s.sessions.AuthenticateMCP(opCtx, cmd.SessionID, cmd.Name)
		})
}

// SubmitMCPOAuthCallback submits an OAuth callback URL for an MCP server.
// The callback URL is never placed in canonical keys, logs, or errors.
func (s *VendorService) SubmitMCPOAuthCallback(ctx context.Context, principal string, cmd *VendorMCPCallbackCommand) error {
	return runCapableVoid(s, ctx, principal, cmd.SessionID, cmd.CommandID, vendorMCPAuthLimit, capLiveMCP,
		[]string{"mcp_oauth_callback", cmd.SessionID, cmd.Name},
		func(opCtx context.Context) error {
			return s.sessions.SubmitMCPOAuthCallback(opCtx, cmd.SessionID, cmd.Name, cmd.CallbackURL)
		})
}

// StopTask stops a background task on a running session.
func (s *VendorService) StopTask(ctx context.Context, principal string, cmd *VendorTaskCommand) error {
	return runCapableVoid(s, ctx, principal, cmd.SessionID, cmd.CommandID, VendorUnaryLimit, capTasks,
		[]string{"stop_task", cmd.SessionID, cmd.TaskID},
		func(opCtx context.Context) error { return s.sessions.StopTask(opCtx, cmd.SessionID, cmd.TaskID) })
}

// BackgroundTask detaches a blocking tool call into the background.
func (s *VendorService) BackgroundTask(ctx context.Context, principal string, cmd *VendorBackgroundTaskCommand) (bool, error) {
	return runCapableExtra(s, ctx, principal, cmd.SessionID, cmd.CommandID, VendorUnaryLimit, capTasks,
		[]string{"background_task", cmd.SessionID, cmd.ToolUseID},
		func(opCtx context.Context) (bool, error) {
			return s.sessions.BackgroundTask(opCtx, cmd.SessionID, cmd.ToolUseID)
		})
}

// CancelQueued interrupts the active turn and cancels queued messages.
func (s *VendorService) CancelQueued(ctx context.Context, principal string, cmd *VendorStop) (VendorInterruptReceipt, error) {
	return runCapableExtra(s, ctx, principal, cmd.SessionID, cmd.CommandID, VendorInterruptLimit, capTasks,
		[]string{"cancel_queued", cmd.SessionID},
		func(opCtx context.Context) (VendorInterruptReceipt, error) {
			return s.sessions.CancelQueued(opCtx, cmd.SessionID)
		})
}
