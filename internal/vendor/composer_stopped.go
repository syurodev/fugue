package vendor

import "fmt"

// What the banner and the composer say about a session whose process has
// stopped (vendor-runtime §10.1). The texts are fixed here: nothing a vendor
// sent is read, because every string from a vendor is data to show, never text
// to act on.

// StoppedSession is the host's record of a stopped session that the notice is
// built from.
type StoppedSession struct {
	State       string
	CloseReason string
	Resumable   bool
	ResumeBlock string
	// LastTurnUnknown is set when the stop came mid-turn.
	LastTurnUnknown bool
	// ExitCode is the code of the vendor_exit notice in the transcript; nil when
	// the notice is not there or its content is locked.
	ExitCode *int
	// DisplayName is the vendor's display name for "<Vendor> exited (code N)".
	DisplayName string
}

// StoppedNotice is the banner text of a stopped session.
type StoppedNotice struct {
	Title string
	// Reason says why the session stopped; Next what to do about it.
	Reason string
	Next   string
	// NeedsBanner is false for a quiet stop, which Send resumes without a word.
	NeedsBanner bool
	// LockedText is the line above a composer that cannot send; empty when
	// Send resumes the session.
	LockedText string
}

// Fixed hint lines of the stopped composer.
const (
	QuietStopHint = "Paused · sending resumes this session"
	ResumingHint  = "Resuming this session…"
)

func closeReasonText(reason string) string {
	switch reason {
	case string(CloseUserRequest):
		return "You closed this session."
	case string(CloseVendorExit):
		return "The vendor process exited on its own."
	case string(CloseHostStop):
		return "The Fugue host stopped this session."
	case string(CloseActorFailure):
		return "The session stopped after an internal error."
	}
	return "This session is closed."
}

func blockedNextText(block string) string {
	switch block {
	case "no_handle":
		return "The vendor has not reported a session id for this session, so it cannot be resumed. Start a new session."
	case "vendor_cannot":
		return "This vendor cannot resume a session. Start a new session."
	case "stop_unproved":
		return "The previous process may still be running on this conversation. Restart the Fugue host, then Resume."
	}
	return "This session cannot be resumed. Start a new session."
}

func lockedTextFor(block string) string {
	switch block {
	case "no_handle":
		return "This session cannot continue: the vendor reported no session id. Start a new session above."
	case "vendor_cannot":
		return "This session cannot continue: this vendor cannot resume. Start a new session above."
	case "stop_unproved":
		return "Restart the Fugue host, then resume this session above."
	}
	return "This session cannot continue. Start a new session above."
}

const (
	nextResumable   = "Send or Resume continues the same conversation with the vendor's own resume. No earlier turn runs again."
	unknownTurnNote = "The last turn may not have finished."
)

// IsStoppedState reports the states whose process is gone.
func IsStoppedState(state string) bool {
	return state == string(StateDetached) || state == string(StateClosed)
}

// SendResumes reports whether Send on a stopped session resumes it: the host
// says it can, and it is not a team member's session, which keeps following
// orchestration (FUG-214). The team lead resumes like a lone session.
func SendResumes(resumable bool, sessionID, teamID, leadSessionID string) bool {
	return resumable && (teamID == "" || leadSessionID == sessionID)
}

// NewStoppedNotice builds the banner text and says whether it needs showing.
func NewStoppedNotice(s *StoppedSession) StoppedNotice {
	reason := "The host restarted while this session ran."
	title := "Session detached"
	if s.State == string(StateClosed) {
		title, reason = "Session closed", closedReason(s)
	}
	if s.LastTurnUnknown {
		reason += " " + unknownTurnNote
	}
	n := StoppedNotice{Title: title, Reason: reason, NeedsBanner: stopNeedsBanner(s), Next: nextResumable}
	if !s.Resumable {
		n.Next, n.LockedText = blockedNextText(s.ResumeBlock), lockedTextFor(s.ResumeBlock)
	}
	return n
}

// closedReason says why a closed session stopped; a vendor_exit names the exit
// code when the client read one.
func closedReason(s *StoppedSession) string {
	if s.CloseReason == string(CloseVendorExit) && s.ExitCode != nil {
		label := s.DisplayName
		if label == "" {
			label = "The vendor"
		}
		return fmt.Sprintf("%s exited (code %d).", label, *s.ExitCode)
	}
	return closeReasonText(s.CloseReason)
}

// stopNeedsBanner is a pure table: the quiet stops (host_stop, user_request, a
// vendor_exit with code 0) show nothing, because Send resumes them. Anything
// else shows the banner; with no exit code to read, a vendor_exit cannot be
// proved clean.
func stopNeedsBanner(s *StoppedSession) bool {
	if s.ResumeBlock != "" || s.LastTurnUnknown || s.State == string(StateDetached) {
		return true
	}
	switch s.CloseReason {
	case string(CloseHostStop), string(CloseUserRequest):
		return false
	case string(CloseVendorExit):
		return s.ExitCode == nil || *s.ExitCode != 0
	default:
		return true
	}
}
