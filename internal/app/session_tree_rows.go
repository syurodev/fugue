package app

import (
	"fmt"
	"sort"
	"strconv"
	"time"

	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// SessionStatus is the host's reading of one session for the sidebar. The host
// has no failed session state, so a row's status is never "failed"; only the
// row state of a session closed by a real error is.
type SessionStatus string

// The session statuses, in the wire enum's names.
const (
	SessionStatusReady         SessionStatus = "ready"
	SessionStatusRunning       SessionStatus = "running"
	SessionStatusNeedsApproval SessionStatus = "needs_approval"
	SessionStatusWaiting       SessionStatus = "waiting"
	SessionStatusFailed        SessionStatus = "failed"
)

// SessionRowState is what a row says about its session: the status, with a
// closed session reading closed (quiet close) or failed (close by a real error).
type SessionRowState string

// The row states: every status, plus closed for a quietly closed session. A
// session closed by a real error reads failed.
const (
	SessionRowStateReady         SessionRowState = "ready"
	SessionRowStateRunning       SessionRowState = "running"
	SessionRowStateNeedsApproval SessionRowState = "needs_approval"
	SessionRowStateWaiting       SessionRowState = "waiting"
	SessionRowStateFailed        SessionRowState = "failed"
	SessionRowStateClosed        SessionRowState = "closed"
)

// SessionRow is one session as the sidebar draws it. Everything that carries
// meaning is decided here, so a client only renders it.
type SessionRow struct {
	SessionID     string
	WorkspaceID   string
	Title         string
	Vendor        string
	Model         string
	Status        SessionStatus
	StatusDetail  string
	PendingCount  int
	Closed        bool
	ClosedByError bool
	RowState      SessionRowState
	StatusLine    string
	UpdatedAt     string
	TeamID        string
	LeadSessionID string
	RoleName      string
	Branch        string
	WorktreePath  string
}

// statusLabel is the short word of a status on a row's second line.
func statusLabel(s SessionStatus) string {
	if s == SessionStatusNeedsApproval {
		return "needs you"
	}
	return string(s)
}

func vendorLabel(vendor string) string {
	switch vendor {
	case VendorClaude:
		return "Claude"
	case VendorCodex:
		return "Codex"
	case VendorAGY:
		return "Antigravity"
	default:
		return "Session"
	}
}

// waitingDetail words a known waiting reason and keeps an unknown one as the
// host sent it.
func waitingDetail(reason string) string {
	switch reason {
	case vendorstore.WaitingVaultLocked:
		return "vault locked"
	case vendorstore.WaitingQuota:
		return "quota reached"
	case vendorstore.WaitingCapacity:
		return "at capacity"
	default:
		return reason
	}
}

// sessionStatus is the status the host reports, never a guess: a pending
// request of the session wins (it needs the user), then the session's own state.
func sessionStatus(v *VendorSessionView, pending int) (SessionStatus, string) {
	if pending > 0 {
		if pending == 1 {
			return SessionStatusNeedsApproval, "1 request"
		}
		return SessionStatusNeedsApproval, strconv.Itoa(pending) + " requests"
	}
	switch v.State {
	case vendorstore.StateRunning:
		return SessionStatusRunning, ""
	case vendorstore.StateStarting:
		return SessionStatusRunning, "starting"
	case vendorstore.StateAwaitingApproval:
		return SessionStatusNeedsApproval, ""
	case vendorstore.StateWaiting:
		return SessionStatusWaiting, waitingDetail(v.WaitingReason)
	case vendorstore.StateClosed:
		return SessionStatusReady, ""
	case vendorstore.StateDetached:
		return SessionStatusReady, vendorstore.StateDetached
	default:
		// A session between turns is still working while subagents run detached from it (FUG-238).
		if v.BackgroundAgents > 0 {
			return SessionStatusRunning, strconv.Itoa(v.BackgroundAgents) + " in background"
		}
		return SessionStatusReady, ""
	}
}

// closedByRealError is a close the user should look at: the vendor or the actor
// failed, or the session cannot resume and the host says why. host_stop,
// user_request and an empty reason are quiet closes.
func closedByRealError(v *VendorSessionView) bool {
	if v.CloseReason == string(vendor.CloseVendorExit) || v.CloseReason == string(vendor.CloseActorFailure) {
		return true
	}
	return !v.Resumable && v.ResumeBlock != ""
}

// sessionDisplayTitle is the vendor's title as plain text; with none yet it
// names the vendor and the root the session runs in.
func sessionDisplayTitle(v *VendorSessionView) string {
	if v.Title != "" {
		return v.Title
	}
	label := vendorLabel(v.Vendor)
	if v.RootName != "" {
		return label + " · " + v.RootName
	}
	return label
}

func rowStateOf(status SessionStatus, closed, byError bool) SessionRowState {
	switch {
	case closed && byError:
		return SessionRowStateFailed
	case closed:
		return SessionRowStateClosed
	default:
		return SessionRowState(status)
	}
}

// sessionTime reads a stored timestamp; an unusable one is the zero time, which
// sorts last and has no age.
func sessionTime(s string) (time.Time, bool) {
	t, err := time.Parse(time.RFC3339Nano, s)
	return t, err == nil
}

// formatAge is how long ago in one unit: now, 5m, 2h, 3d.
func formatAge(d time.Duration) string {
	switch {
	case d < time.Minute:
		return "now"
	case d < time.Hour:
		return fmt.Sprintf("%dm", int(d/time.Minute))
	case d < 24*time.Hour:
		return fmt.Sprintf("%dh", int(d/time.Hour))
	default:
		return fmt.Sprintf("%dd", int(d/(24*time.Hour)))
	}
}

// statusLine is the second line of a row: the state, plus how long ago it was
// last active for an idle or closed session. A closed session reads
// "closed · 3d", never "ready · closed".
func statusLine(r *SessionRow, now time.Time) string {
	age := ""
	if t, ok := sessionTime(r.UpdatedAt); ok {
		age = formatAge(now.Sub(t))
	}
	join := func(head, tail string) string {
		if tail == "" {
			return head
		}
		return head + " · " + tail
	}
	switch {
	case r.Closed:
		return join("closed", age)
	case r.StatusDetail != "":
		return join(statusLabel(r.Status), r.StatusDetail)
	case r.Status == SessionStatusReady:
		return join(statusLabel(r.Status), age)
	default:
		return statusLabel(r.Status)
	}
}

// buildSessionRows turns the host's sessions into rows, newest activity first;
// a session with no usable time sorts last. The sort is stable, so ties keep
// the order the store gave.
func buildSessionRows(views []VendorSessionView, pending map[string]int, now time.Time) []SessionRow {
	rows := make([]SessionRow, 0, len(views))
	for i := range views {
		v := &views[i]
		count := pending[v.ID]
		status, detail := sessionStatus(v, count)
		closed := v.State == vendorstore.StateClosed
		byError := closed && closedByRealError(v)
		row := SessionRow{
			SessionID: v.ID, WorkspaceID: v.WorkspaceID, Title: sessionDisplayTitle(v), Vendor: v.Vendor, Model: v.Model,
			Status: status, StatusDetail: detail, PendingCount: count, Closed: closed, ClosedByError: byError,
			RowState: rowStateOf(status, closed, byError), UpdatedAt: v.UpdatedAt,
			TeamID: v.TeamID, LeadSessionID: v.LeadSessionID, RoleName: v.RoleName, Branch: v.Branch, WorktreePath: v.WorktreePath,
		}
		row.StatusLine = statusLine(&row, now)
		rows = append(rows, row)
	}
	sort.SliceStable(rows, func(a, b int) bool {
		ta, okA := sessionTime(rows[a].UpdatedAt)
		tb, okB := sessionTime(rows[b].UpdatedAt)
		if okA != okB {
			return okA
		}
		return ta.After(tb)
	})
	return rows
}
