package app

import (
	"errors"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/agy"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendoradapter/codex"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// validateVendorProfile reuses the vetted adapter profile allowlist, so a value
// that would not reach argv or RPC never reaches spawn either. The value is
// never echoed back.
func validateVendorProfile(profile VendorProfile) error {
	return validateVendorProfileFor(VendorClaude, profile)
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
		CloseReason: info.CloseReason,
	}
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
