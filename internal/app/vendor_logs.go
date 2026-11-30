package app

import (
	"context"
	"log/slog"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

func (s *VendorService) log() *slog.Logger {
	if s.logger != nil {
		return s.logger
	}
	return slog.Default()
}

func (s *VendorService) logProbeResult(ctx context.Context, name string, probe *vendor.Probe) {
	logger := s.log()
	logger.InfoContext(ctx, "vendor probe completed",
		"vendor", name,
		"version", probe.Version,
		"in_range", probe.VersionTested,
		"login", string(probe.Login),
		"capability", probe.Capability,
	)
	if probe.VersionTested {
		return
	}
	s.warnedMu.Lock()
	if s.warnedVersion == nil {
		s.warnedVersion = make(map[string]string)
	}
	alreadyWarned := s.warnedVersion[name] == probe.Version
	if !alreadyWarned {
		s.warnedVersion[name] = probe.Version
	}
	s.warnedMu.Unlock()
	if !alreadyWarned {
		logger.WarnContext(ctx, "vendor CLI version is outside the tested range",
			"vendor", name,
			"version", probe.Version,
			"range", probe.TestedRange,
		)
	}
}

func (a *vendorSessionActor) logSessionStart(ctx context.Context, mode string) {
	a.manager.deps.Logger.InfoContext(ctx, "vendor session started",
		"session_id", a.info.ID,
		"vendor", a.info.Vendor,
		"account_id", a.info.AccountID,
		"workspace_id", a.info.WorkspaceID,
		"root", a.info.WorkspaceRoot,
		"mode", mode,
	)
}

func (a *vendorSessionActor) logSessionStop(ctx context.Context, reason, stopProof string) {
	a.manager.deps.Logger.InfoContext(ctx, "vendor session stopped",
		"session_id", a.info.ID,
		"vendor", a.info.Vendor,
		"account_id", a.info.AccountID,
		"workspace_id", a.info.WorkspaceID,
		"root", a.info.WorkspaceRoot,
		"reason", reason,
		"stop_proof", stopProof,
	)
}

// logSessionStopExit logs a stop; a process that ended by itself adds its exit
// code. The stderr tail is never logged here.
func (a *vendorSessionActor) logSessionStopExit(ctx context.Context, reason, stopProof string, exit *vendorExit) {
	if exit == nil {
		a.logSessionStop(ctx, reason, stopProof)
		return
	}
	a.manager.deps.Logger.InfoContext(ctx, "vendor session stopped",
		"session_id", a.info.ID,
		"vendor", a.info.Vendor,
		"account_id", a.info.AccountID,
		"workspace_id", a.info.WorkspaceID,
		"root", a.info.WorkspaceRoot,
		"reason", reason,
		"stop_proof", stopProof,
		"exit_code", exit.code,
	)
}

func (a *vendorSessionActor) logTurnStart(ctx context.Context, turnID string) {
	if a.turnStartedAt == nil {
		a.turnStartedAt = make(map[string]time.Time)
	}
	if a.turnItemCount == nil {
		a.turnItemCount = make(map[string]int)
	}
	a.turnStartedAt[turnID] = a.manager.deps.Clock.Now()
	a.turnItemCount[turnID] = 0
	a.manager.deps.Logger.InfoContext(ctx, "vendor turn started",
		"session_id", a.info.ID,
		"turn_id", turnID,
	)
}

func (a *vendorSessionActor) logTurnEnd(ctx context.Context, turnID, status string) {
	var dur time.Duration
	if started, ok := a.turnStartedAt[turnID]; ok {
		dur = a.manager.deps.Clock.Now().Sub(started)
		delete(a.turnStartedAt, turnID)
	}
	items := a.turnItemCount[turnID]
	delete(a.turnItemCount, turnID)
	a.manager.deps.Logger.InfoContext(ctx, "vendor turn ended",
		"session_id", a.info.ID,
		"turn_id", turnID,
		"status", status,
		"duration", dur,
		"item_count", items,
	)
}

func (a *vendorSessionActor) closeTrace() {
	if a.traceTap != nil {
		a.traceTap.Close()
	}
}

func (a *vendorSessionActor) logError(ctx context.Context, msg string, err error) {
	a.manager.deps.Logger.ErrorContext(ctx, msg,
		"session_id", a.info.ID,
		"error_code", string(errcode.CodeOf(err)),
	)
}

func (s *SessionToolService) logApprovalRelayed(ctx context.Context, sessionID, requestID, toolName string) {
	s.log().InfoContext(ctx, "approval relayed",
		"session_id", sessionID,
		"request_id", requestID,
		"tool_name", toolName,
	)
}

func (s *SessionToolService) logApprovalAnswered(ctx context.Context, sessionID, requestID, toolName, decision string) {
	s.log().InfoContext(ctx, "approval answered",
		"session_id", sessionID,
		"request_id", requestID,
		"tool_name", toolName,
		"decision", decision,
	)
}

func (s *SessionToolService) logApprovalAllowed(ctx context.Context, sessionID, requestID, toolName string, allow bool) {
	decision := approveOptionDeny
	if allow {
		decision = approveOptionAllow
	}
	s.logApprovalAnswered(ctx, sessionID, requestID, toolName, decision)
}
