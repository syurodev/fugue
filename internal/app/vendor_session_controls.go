package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

type vaultInterruptResult struct {
	turnID string
	err    error
}

type actorCloseResult struct {
	reason vendor.CloseReason
	proof  process.StopProof
	err    error
}

type controlOpKind uint8

const (
	controlOpSetModel controlOpKind = iota
	controlOpContextUsage
	controlOpMCPStatus
	controlOpMCPReconnect
	controlOpMCPToggle
	controlOpMCPAuthenticate
	controlOpMCPCallback
	controlOpStopTask
	controlOpBackgroundTask
	controlOpCancelQueued
	controlOpSetEffort
	controlOpRecordProfile
)

type actorControl struct {
	op          controlOpKind
	model       string
	name        string
	enabled     bool
	callbackURL string
	taskID      string
	toolUseID   string
	effort      string
	// onlyFrom makes an effort change conditional on the recorded level, and
	// resetOut says whether it ran.
	onlyFrom *string
	resetOut *bool
	// recordModel and recordEffort are written to the record alone.
	recordModel, recordEffort *string

	usageOut   *vendor.ContextUsage
	serversOut *[]vendor.MCPServerStatus
	authOut    *vendor.MCPAuth
	bgOut      *bool
	receiptOut *vendor.InterruptReceipt
}

func (a *vendorSessionActor) observeActivity(obs *vendor.Observation) {
	if obs.Activity == nil && obs.Subagent == nil {
		return
	}
	if obs.Activity != nil {
		a.activity.Name = obs.Activity.Name
		a.activity.ThinkingTokens = obs.Activity.ThinkingTokens
		a.activity.BackgroundAgents = obs.Activity.BackgroundAgents
	}
	if obs.Subagent != nil {
		a.activity.SubagentParentItemID = obs.Subagent.ParentItemID
		a.activity.SubagentEvents = obs.Subagent.Events
	}
	a.manager.activity.Set(a.info.ID, a.activity)
}

func (a *vendorSessionActor) handleControl(ctx context.Context, c *actorControl) error {
	if a.detaching {
		return vendor.ErrSessionClosed
	}
	if c == nil {
		return errcode.New(errcode.InvalidArgument, "missing control payload")
	}
	handlers := map[controlOpKind]func(context.Context, *actorControl) error{
		controlOpSetModel:     func(ctx context.Context, c *actorControl) error { return a.runSetModel(ctx, c.model) },
		controlOpContextUsage: func(ctx context.Context, c *actorControl) error { return a.runContextUsage(ctx, c.usageOut) },
		controlOpMCPStatus:    a.runMCPStatus,
		controlOpMCPReconnect: func(ctx context.Context, c *actorControl) error {
			return a.withMCP(func(ctrl vendor.MCPController) error {
				return a.mapControlError(ctx, "vendor mcp reconnect failed", ctrl.ReconnectMCP(ctx, c.name))
			})
		},
		controlOpMCPToggle: func(ctx context.Context, c *actorControl) error {
			return a.withMCP(func(ctrl vendor.MCPController) error {
				return a.mapControlError(ctx, "vendor mcp toggle failed", ctrl.ToggleMCP(ctx, c.name, c.enabled))
			})
		},
		controlOpMCPAuthenticate: a.runMCPAuth,
		controlOpMCPCallback: func(ctx context.Context, c *actorControl) error {
			return a.withMCP(func(ctrl vendor.MCPController) error {
				return a.mapControlError(ctx, "vendor mcp callback failed", ctrl.SubmitMCPOAuthCallbackURL(ctx, c.name, c.callbackURL))
			})
		},
		controlOpStopTask: func(ctx context.Context, c *actorControl) error {
			return a.withTasks(func(ctrl vendor.TaskController) error {
				return a.mapControlError(ctx, "vendor stop task failed", ctrl.StopTask(ctx, c.taskID))
			})
		},
		controlOpBackgroundTask: a.runBackgroundTask,
		controlOpCancelQueued:   a.runCancelQueued,
		controlOpSetEffort:      a.runConditionalEffort,
		controlOpRecordProfile:  a.runRecordProfile,
	}
	fn, ok := handlers[c.op]
	if !ok {
		return errcode.New(errcode.InvalidArgument, "unknown control operation")
	}
	return fn(ctx, c)
}

func (a *vendorSessionActor) runMCPStatus(ctx context.Context, c *actorControl) error {
	return a.withMCP(func(ctrl vendor.MCPController) error {
		servers, err := ctrl.ReadMCPStatus(ctx)
		if err != nil {
			return a.mapControlError(ctx, "vendor mcp status failed", err)
		}
		*c.serversOut = servers
		return nil
	})
}

func (a *vendorSessionActor) runMCPAuth(ctx context.Context, c *actorControl) error {
	return a.withMCP(func(ctrl vendor.MCPController) error {
		auth, err := ctrl.AuthenticateMCP(ctx, c.name)
		if err != nil {
			return a.mapControlError(ctx, "vendor mcp authenticate failed", err)
		}
		*c.authOut = auth
		return nil
	})
}

func (a *vendorSessionActor) runBackgroundTask(ctx context.Context, c *actorControl) error {
	return a.withTasks(func(ctrl vendor.TaskController) error {
		bg, err := ctrl.BackgroundTask(ctx, c.toolUseID)
		if err != nil {
			return a.mapControlError(ctx, "vendor background task failed", err)
		}
		*c.bgOut = bg
		return nil
	})
}

func (a *vendorSessionActor) runCancelQueued(ctx context.Context, c *actorControl) error {
	if a.turnID == "" {
		return vendor.ErrTurnNotRunning
	}
	return a.withTasks(func(ctrl vendor.TaskController) error {
		receipt, err := ctrl.CancelQueuedTurn(ctx, vendor.TurnRef{ID: a.turnID})
		if err != nil {
			return a.mapControlError(ctx, "vendor cancel queued failed", err)
		}
		*c.receiptOut = receipt
		return nil
	})
}

func (a *vendorSessionActor) runSetModel(ctx context.Context, model string) error {
	switcher, ok := a.session.(vendor.ModelSwitcher)
	if !ok {
		return errcode.New(errcode.VendorUnsupported, "the vendor does not support live model switching")
	}
	if err := switcher.SetModel(ctx, model); err != nil {
		return a.mapControlError(ctx, "vendor model switch failed", err)
	}
	a.manager.activity.SetModel(a.info.ID, model)
	state, waiting := stateToStore(a.state)
	if err := a.append(ctx, &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, State: state, WaitingReason: waiting, Model: &model,
	}); err != nil {
		return err
	}
	a.info.Model = model
	return nil
}

func (a *vendorSessionActor) runContextUsage(ctx context.Context, out *vendor.ContextUsage) error {
	reader, ok := a.session.(vendor.ContextUsageReader)
	if !ok {
		return errcode.New(errcode.VendorUnsupported, "the vendor does not support context usage")
	}
	usage, err := reader.ReadContextUsage(ctx)
	if err != nil {
		return a.mapControlError(ctx, "vendor context usage failed", err)
	}
	*out = usage
	return nil
}

func (a *vendorSessionActor) withMCP(fn func(vendor.MCPController) error) error {
	ctrl, ok := a.session.(vendor.MCPController)
	if !ok {
		return errcode.New(errcode.VendorUnsupported, "the vendor does not support live MCP control")
	}
	return fn(ctrl)
}

func (a *vendorSessionActor) withTasks(fn func(vendor.TaskController) error) error {
	ctrl, ok := a.session.(vendor.TaskController)
	if !ok {
		return errcode.New(errcode.VendorUnsupported, "the vendor does not support background task control")
	}
	return fn(ctrl)
}

func (a *vendorSessionActor) mapControlError(ctx context.Context, msg string, err error) error {
	a.logError(ctx, msg, err)
	if errors.Is(err, vendor.ErrSessionClosed) {
		return vendor.ErrSessionClosed
	}
	return safeActorError(err)
}

func (m *VendorSessions) liveModel(sessionID string) (string, bool) {
	return m.activity.GetModel(sessionID)
}

// SetModel asks the session actor to switch its model mid-session.
func (m *VendorSessions) SetModel(ctx context.Context, sessionID, model string) error {
	return m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpSetModel, model: model},
	})
}

// ContextUsage reads the running session's /context breakdown.
func (m *VendorSessions) ContextUsage(ctx context.Context, sessionID string) (vendor.ContextUsage, error) {
	var out vendor.ContextUsage
	err := m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpContextUsage, usageOut: &out},
	})
	return out, err
}

// MCPStatus lists the running session's MCP servers.
func (m *VendorSessions) MCPStatus(ctx context.Context, sessionID string) ([]vendor.MCPServerStatus, error) {
	var out []vendor.MCPServerStatus
	err := m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpMCPStatus, serversOut: &out},
	})
	return out, err
}

// ReconnectMCP reconnects one MCP server on the running session.
func (m *VendorSessions) ReconnectMCP(ctx context.Context, sessionID, name string) error {
	return m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpMCPReconnect, name: name},
	})
}

// ToggleMCP enables or disables one MCP server on the running session.
func (m *VendorSessions) ToggleMCP(ctx context.Context, sessionID, name string, enabled bool) error {
	return m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpMCPToggle, name: name, enabled: enabled},
	})
}

// AuthenticateMCP starts OAuth login for one MCP server on the running session.
func (m *VendorSessions) AuthenticateMCP(ctx context.Context, sessionID, name string) (vendor.MCPAuth, error) {
	var out vendor.MCPAuth
	err := m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpMCPAuthenticate, name: name, authOut: &out},
	})
	return out, err
}

// SubmitMCPOAuthCallback submits an OAuth callback URL to the running session.
func (m *VendorSessions) SubmitMCPOAuthCallback(ctx context.Context, sessionID, name, callbackURL string) error {
	return m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpMCPCallback, name: name, callbackURL: callbackURL},
	})
}

// StopTask stops one background task on the running session.
func (m *VendorSessions) StopTask(ctx context.Context, sessionID, taskID string) error {
	return m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpStopTask, taskID: taskID},
	})
}

// BackgroundTask detaches one blocking tool call into the background.
func (m *VendorSessions) BackgroundTask(ctx context.Context, sessionID, toolUseID string) (bool, error) {
	var out bool
	err := m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpBackgroundTask, toolUseID: toolUseID, bgOut: &out},
	})
	return out, err
}

// CancelQueued interrupts the active turn and cancels queued messages.
func (m *VendorSessions) CancelQueued(ctx context.Context, sessionID string) (vendor.InterruptReceipt, error) {
	var out vendor.InterruptReceipt
	err := m.call(ctx, sessionID, &actorCommand{
		kind:    commandControl,
		control: &actorControl{op: controlOpCancelQueued, receiptOut: &out},
	})
	return out, err
}
