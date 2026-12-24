package app

import (
	"context"
	"errors"
	"log/slog"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/agy"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendoradapter/codex"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// The operation names of the vendor RPC boundary, shared by the refusal log
// and the dedup canonical of each call.
const (
	vendorOpStart        = "start"
	vendorOpResume       = "resume"
	vendorOpSend         = "send"
	vendorOpSteer        = "steer"
	vendorOpQueue        = "queue_prompt"
	vendorOpCancelQueued = "cancel_queued_prompts"
)

// The refusal log keys (FUG-192); logFieldVendor lives with the model cache.
const (
	logFieldOperation   = "operation"
	logFieldWorkspaceID = "workspace_id"
	logFieldSessionID   = "session_id"
	logFieldErrorCode   = "error_code"
)

// validateVendorProfile reuses the vetted adapter profile allowlist, so a value
// that would not reach argv or RPC never reaches spawn either. The value is
// never echoed back.
func validateVendorProfile(profile VendorProfile) error {
	return validateVendorProfileFor(VendorClaude, profile)
}

// Start validates the vendor, profile and workspace root, then spawns a
// session. A refused call is logged with metadata only (FUG-192, vendor-runtime
// §17): operation, vendor, workspace_id, the session when present, and
// error_code. Prompt text, attachment bytes and profile values never reach the
// log.
func (s *VendorService) Start(ctx context.Context, principal string, cmd *StartVendorSession) (VendorSessionView, error) {
	view, err := s.startSession(ctx, principal, cmd)
	s.logRefusal(ctx, vendorOpStart, cmd.Vendor, cmd.WorkspaceID, "", err)
	return view, err
}

// Resume attaches a new process to a stopped session's stored handle and logs
// every refused call with the session the request names.
func (s *VendorService) Resume(ctx context.Context, principal string, cmd *ResumeVendorSession) (VendorSessionView, error) {
	view, err := s.resumeSession(ctx, principal, cmd)
	s.logRefusal(ctx, vendorOpResume, "", cmd.WorkspaceID, cmd.SessionID, err)
	return view, err
}

// slowDeliveryLog is the delivery time worth a log line.
const slowDeliveryLog = time.Second

// logSlowDelivery records a slow Send or Steer. The time includes the wait for
// the session actor, so a snapshot or a turn's end it was busy with shows here.
func (s *VendorService) logSlowDelivery(ctx context.Context, operation, sessionID string, elapsed time.Duration, err error) {
	if elapsed < slowDeliveryLog {
		return
	}
	s.log().InfoContext(ctx, "a slow vendor input delivery finished", logFieldOperation, operation,
		logFieldSessionID, sessionID, "elapsed_ms", elapsed.Milliseconds(), "delivered", err == nil)
}

// logRefusal records one refused vendor RPC at WARN. It carries the request's
// identifying metadata only; every field the request does not name is omitted.
func (s *VendorService) logRefusal(ctx context.Context, operation, vendorName, workspaceID, sessionID string, err error) {
	if err == nil {
		return
	}
	attrs := make([]any, 0, 8)
	attrs = append(attrs,
		logFieldOperation, operation,
		logFieldErrorCode, string(errcode.CodeOf(err)),
	)
	if vendorName != "" {
		attrs = append(attrs, logFieldVendor, vendorName)
	}
	if workspaceID != "" {
		attrs = append(attrs, logFieldWorkspaceID, workspaceID)
	}
	if sessionID != "" {
		attrs = append(attrs, logFieldSessionID, sessionID)
	}
	s.log().WarnContext(ctx, "vendor rpc refused", attrs...)
}

func validateVendorProfileFor(vendorName string, profile VendorProfile) error {
	spec := &vendor.StartSpec{Model: profile.Model, Effort: profile.Effort, ResumeSessionID: profile.ResumeSessionID, PermissionMode: profile.PermissionMode}
	switch vendorName {
	case VendorCodex:
		if _, err := codex.BuildArgv(codex.DefaultBinary, spec); err != nil {
			return profileError(err)
		}
		return nil
	case VendorAGY:
		if _, err := agy.BuildArgv(agy.DefaultBinary, spec); err != nil {
			return profileError(err)
		}
		return nil
	default:
		if _, err := claude.BuildArgv(claude.DefaultBinary, spec); err != nil {
			return profileError(err)
		}
		return nil
	}
}

// stoppedSessionError tells a send to a session with no live actor whether the
// session is gone or only stopped. A stopped session (detached or closed, as an
// actor failure leaves it) is resumable state, so the caller gets the typed
// session-state error that says to resume, not the not-found one.
func (s *VendorService) stoppedSessionError(ctx context.Context, sessionID string, err error) error {
	if !errors.Is(err, vendorstore.ErrSessionNotFound) {
		return err
	}
	info, snapErr := s.store.Snapshot(ctx, sessionID)
	if snapErr != nil || !isStoppedState(info.State) {
		return err
	}
	return errcode.New(errcode.VendorSessionState, "the vendor session is stopped; resume it to continue")
}

// profileError keeps the typed invalid-mode code and folds every other profile
// rejection into the generic one; the value is never echoed.
func profileError(err error) error {
	if errcode.CodeOf(err) == errcode.VendorInvalidMode {
		return vendor.ErrInvalidMode
	}
	return errcode.New(errcode.VendorInvalidProfile, "a session profile value is not allowed")
}

func vendorSessionView(info *vendorstore.Session) VendorSessionView {
	return VendorSessionView{
		ID: info.ID, Vendor: info.Vendor, State: info.State, WaitingReason: info.WaitingReason,
		CreatedAt: info.CreatedAt, UpdatedAt: info.UpdatedAt, WorkspaceID: info.WorkspaceID,
		Model: info.Model, Effort: info.Effort, PermissionMode: info.PermissionMode, RootName: info.WorkspaceRoot,
		CloseReason: info.CloseReason, Branch: info.Branch, WorktreePath: info.WorktreePath,
	}
}

// checkoutOf reads the branch and linked worktree of a new session's working
// directory with one git call. The answer is stored with the session, so the
// session list never runs git; any failure leaves both empty.
func (s *VendorService) checkoutOf(ctx context.Context, cwd string) (branch, worktree string) {
	if s.git == nil {
		return "", ""
	}
	co, err := s.git.CheckoutOf(ctx, cwd)
	if err != nil {
		slog.DebugContext(ctx, "reading the session checkout failed", "error_code", string(errcode.CodeOf(err)))
		return "", ""
	}
	return co.Branch, co.Worktree
}

func (s *VendorService) enrichSessionView(ctx context.Context, info *vendorstore.Session) VendorSessionView {
	view := vendorSessionView(info)
	view.Title = s.store.SessionTitle(ctx, info)
	view.Resumable = s.sessions.Resumable(ctx, info)
	view.ResumeBlock = s.sessions.ResumeBlock(ctx, info)
	view.LastTurnUnknown = s.lastTurnUnknown(ctx, info)
	view.AvailablePermissionModes = s.sessions.availablePermissionModes(view.ID)
	view.setActivity(s.sessions.Activity(view.ID))
	if model, ok := s.sessions.liveModel(view.ID); ok {
		view.Model = model
	}
	return view
}

// lastTurnUnknown reports whether a stopped session left its newest turn
// unknown. A running session, or a read that fails, reports false.
func (s *VendorService) lastTurnUnknown(ctx context.Context, info *vendorstore.Session) bool {
	if !isStoppedState(info.State) {
		return false
	}
	outcome, err := s.store.LastTurnOutcome(ctx, info.ID)
	return err == nil && outcome == vendorstore.OutcomeUnknown
}

// publicVendorError maps actor, store and adapter failures onto typed public
// codes with fixed messages; nothing from the vendor process passes through.
func publicVendorError(err error) error {
	switch {
	case err == nil:
		return nil
	case errors.Is(err, vendorstore.ErrSessionNotFound):
		return errcode.New(errcode.VendorSessionNotFound, "the vendor session is not live")
	case errors.Is(err, ErrVendorSessionCapacity):
		// The typed capacity error rides as the cause so the Host API can
		// carry its counts in the error detail; they are plain numbers.
		return errcode.Wrap(errcode.VendorCapacity, "the host already runs the maximum number of vendor sessions", err)
	case errors.Is(err, vendor.ErrTurnNotRunning):
		return errcode.New(errcode.VendorTurnNotActive, "no vendor turn is running")
	}
	code := errcode.CodeOf(err)
	switch {
	case strings.HasPrefix(string(code), "vendor.") || strings.HasPrefix(string(code), "workspace."):
		return err
	case code == errcode.FailedPrecondition:
		return errcode.New(errcode.VendorSessionState, "the vendor session state does not allow the operation")
	case code.IsPublic():
		return errcode.New(code, "the vendor session operation failed")
	default:
		return errcode.New(errcode.Internal, "the vendor session operation failed")
	}
}
