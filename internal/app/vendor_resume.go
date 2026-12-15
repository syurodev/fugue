package app

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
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

// Resume block codes, in the order the host reports them when several
// conditions are missing (host-api v0.29 resume_block).
const (
	resumeBlockNoHandle     = "no_handle"
	resumeBlockVendorCannot = "vendor_cannot"
	resumeBlockStopUnproved = "stop_unproved"
)

// resumeBlockCode names the first reason a stored session cannot continue in
// a new process, judged from its record and its vendor's capability alone: an
// id to resume, a vendor that can, and a previous process known to be stopped.
// Empty means none. The Resumable flag, the resume_block field and Resume all
// read it, so the button, the explanation and the refusal agree (vendor-runtime §10.1).
func (m *VendorSessions) resumeBlockCode(ctx context.Context, info *vendorstore.Session) string {
	switch {
	case info.ResumeHandle == "":
		return resumeBlockNoHandle
	case !m.vendorSupportsResume(ctx, info.Vendor):
		return resumeBlockVendorCannot
	case info.StopProof == vendorstore.StopUnknown:
		return resumeBlockStopUnproved
	}
	return ""
}

// resumeBlockError is the refusal for a block code. It is the session-state
// code with fixed text, never text from a vendor.
func resumeBlockError(code string) error {
	switch code {
	case "":
		return nil
	case resumeBlockNoHandle:
		return errcode.New(errcode.VendorSessionState, msgResumeNoHandle)
	case resumeBlockVendorCannot:
		return errcode.New(errcode.VendorSessionState, msgResumeNoVendorCap)
	default:
		return errcode.New(errcode.VendorSessionState, msgResumeProofUnk)
	}
}

// Resumable reports whether the host could resume the session now, apart from
// the vault, the working directory and the session cap, which only the call checks.
func (m *VendorSessions) Resumable(ctx context.Context, info *vendorstore.Session) bool {
	return m.resumeBlockCode(ctx, info) == ""
}

// ResumeBlock is the resume_block of a session: empty unless it is stopped and
// cannot resume.
func (m *VendorSessions) ResumeBlock(ctx context.Context, info *vendorstore.Session) string {
	if !isStoppedState(info.State) {
		return ""
	}
	return m.resumeBlockCode(ctx, info)
}

func isStoppedState(state string) bool {
	return state == vendorstore.StateDetached || state == vendorstore.StateClosed
}

// resumeRefusal adds the state check: only a stopped session resumes.
func (m *VendorSessions) resumeRefusal(ctx context.Context, info *vendorstore.Session) error {
	if !isStoppedState(info.State) {
		return errcode.New(errcode.VendorSessionState, msgResumeNotStopped)
	}
	return resumeBlockError(m.resumeBlockCode(ctx, info))
}

// resumeCwdError turns a missing workspace root into the resume refusal.
func resumeCwdError(err error) error {
	if errcode.CodeOf(err) == errcode.WorkspaceRootMissing {
		return errcode.New(errcode.VendorSessionState, msgResumeCwdMissing)
	}
	return err
}

// resumeSubagentLimit bounds the stored subagents a resume hands the adapter;
// it matches what the adapter keeps for a later resume.
const resumeSubagentLimit = 128

// storedSubagents reads the session's stored Subagent items for the resume
// spec. Reading them is best effort: without them only the frames of a
// subagent resumed after this restart are lost, as before, so a failure is
// logged and never blocks the resume (FUG-333).
func (m *VendorSessions) storedSubagents(ctx context.Context, sessionID string) []transcript.Item {
	items, err := m.deps.Transcripts.SubagentItems(ctx, sessionID, resumeSubagentLimit)
	if err != nil {
		m.deps.Logger.WarnContext(ctx, "resume: the stored subagents could not be read",
			"session_id", sessionID, "code", errcode.CodeOf(err))
		return nil
	}
	return items
}

// subagentTurnIDs lists the turns the stored subagents belong to.
func subagentTurnIDs(items []transcript.Item) []string {
	turns := make([]string, 0, len(items))
	for i := range items {
		turns = append(turns, items[i].TurnID)
	}
	return turns
}
