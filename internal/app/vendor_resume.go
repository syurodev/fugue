package app

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// Refusal messages of a resume (vendor-runtime §10.1). They are fixed text:
// nothing from the vendor or the filesystem is copied in.
const (
	msgResumeNotStopped  = "the session is still active; only a stopped session can be resumed"
	msgResumeNoHandle    = "the vendor has not reported a session id for this session, so it cannot be resumed; start a new session"
	msgResumeNoVendorCap = "this vendor cannot resume a session; start a new session"
	msgResumeProofUnk    = "the previous process may still be running on this conversation; restart the Fugue host, then resume"
	msgResumeCwdMissing  = "the working directory of this session no longer exists; restore it or start a new session"
)

// resumeBlock returns the reason a stored session cannot continue in a new
// process, judged from its record and its vendor's capability alone: an id to
// resume, a vendor that can, and a previous process known to be stopped. The
// Resumable flag and Resume both use it, so the button and the refusal agree
// (vendor-runtime §10.1).
func (m *VendorSessions) resumeBlock(ctx context.Context, info *vendorstore.Session) error {
	switch {
	case info.ResumeHandle == "":
		return errcode.New(errcode.FailedPrecondition, msgResumeNoHandle)
	case !m.vendorSupportsResume(ctx, info.Vendor):
		return errcode.New(errcode.FailedPrecondition, msgResumeNoVendorCap)
	case info.StopProof == vendorstore.StopUnknown:
		return errcode.New(errcode.FailedPrecondition, msgResumeProofUnk)
	}
	return nil
}

// Resumable reports whether the host could resume the session now, apart from
// the vault, the working directory and the session cap, which only the call checks.
func (m *VendorSessions) Resumable(ctx context.Context, info *vendorstore.Session) bool {
	return m.resumeBlock(ctx, info) == nil
}

// resumeRefusal adds the state check: only a stopped session resumes.
func (m *VendorSessions) resumeRefusal(ctx context.Context, info *vendorstore.Session) error {
	if info.State != vendorstore.StateDetached && info.State != vendorstore.StateClosed {
		return errcode.New(errcode.FailedPrecondition, msgResumeNotStopped)
	}
	return m.resumeBlock(ctx, info)
}

// publicResumeError keeps the fixed message of a refusal on the wire as the
// session-state code, which Connect reports as FailedPrecondition.
func publicResumeError(err error) error {
	if errcode.CodeOf(err) == errcode.FailedPrecondition {
		_, msg := errcode.Expose(err)
		return errcode.New(errcode.VendorSessionState, msg)
	}
	return publicVendorError(err)
}

// resumeCwdError turns a missing workspace root into the resume refusal.
func resumeCwdError(err error) error {
	if errcode.CodeOf(err) == errcode.WorkspaceRootMissing {
		return errcode.New(errcode.VendorSessionState, msgResumeCwdMissing)
	}
	return err
}
