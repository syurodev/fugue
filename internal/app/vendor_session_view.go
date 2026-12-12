package app

import (
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// VendorSessionView is the safe list shape of one session.
type VendorSessionView struct {
	ID            string `json:"session_id"`
	Vendor        string `json:"vendor"`
	State         string `json:"state"`
	WaitingReason string `json:"waiting_reason,omitempty"`
	CreatedAt     string `json:"created_at"`
	UpdatedAt     string `json:"updated_at"`
	// WorkspaceID names the workspace the session is bound to at creation
	// (Q-57), which the app's sidebar groups sessions by (F10.14).
	WorkspaceID string `json:"workspace_id,omitempty"`
	Model       string `json:"model,omitempty"`
	Effort      string `json:"effort,omitempty"`
	// PermissionMode is the mode the vendor reported as in effect, in the
	// vendor's own name (vendor-runtime §7); PendingPermissionMode is a switch
	// the vendor holds for its next turn and is set only on a SetMode answer.
	PermissionMode        string `json:"permission_mode,omitempty"`
	PendingPermissionMode string `json:"pending_permission_mode,omitempty"`
	// AvailablePermissionModes is the allowlisted modes this live session
	// offers when the vendor lists them per session (agy); empty means the whole
	// allowlist of the vendor's capability.
	AvailablePermissionModes []string `json:"available_permission_modes,omitempty"`
	// RootName names the workspace root the session runs in, never a path.
	RootName string `json:"root_name,omitempty"`
	// Title is the one-line title the vendor gave the session; clients show it
	// as plain text and fall back to the vendor and root name when it is empty.
	// It is sealed in the store (INV-09), so it is empty while the vault is locked.
	Title string `json:"title,omitempty"`
	// CloseReason is the reason the host recorded when the session closed
	// (vendor-runtime §10.1); empty until then.
	CloseReason string `json:"close_reason,omitempty"`
	// Resumable is the host's reading of the stored id, the vendor's resume
	// capability and the stop proof; the call still checks everything.
	Resumable bool `json:"resumable,omitempty"`
	// ResumeBlock says why a stopped session cannot resume: no_handle,
	// vendor_cannot or stop_unproved; empty otherwise.
	ResumeBlock string `json:"resume_block,omitempty"`
	// Activity is the live state of the running turn (queued, requesting, a
	// vendor status) and ActivityThinkingTokens its thinking-token count. Both
	// live in memory only and are empty when no turn runs.
	Activity               string `json:"activity,omitempty"`
	ActivityThinkingTokens int64  `json:"activity_thinking_tokens,omitempty"`
	// SubagentParentItemID and SubagentEvents carry the live nested-work tally
	// for a running Task tool call. Both live in memory only.
	SubagentParentItemID string `json:"subagent_parent_item_id,omitempty"`
	SubagentEvents       int    `json:"subagent_events,omitempty"`
	// BackgroundAgents counts the subagents running detached from the turn;
	// the session is not idle while it is above zero. Memory only.
	BackgroundAgents int `json:"background_agents,omitempty"`
	// LastTurnUnknown is set on a stopped session whose newest turn ended
	// unknown: the stop came mid-turn, so that turn may not have finished.
	LastTurnUnknown bool `json:"last_turn_unknown,omitempty"`
	// TeamID, LeadSessionID and RoleName place a team session in the sidebar's
	// tree (FUG-230): the lead session id is the same on the lead and on every
	// member, and all three are empty for a lone session. Branch and
	// WorktreePath are read once when the session starts; the worktree folder
	// is set only for a linked worktree.
	TeamID        string `json:"team_id,omitempty"`
	LeadSessionID string `json:"lead_session_id,omitempty"`
	RoleName      string `json:"role_name,omitempty"`
	Branch        string `json:"branch,omitempty"`
	WorktreePath  string `json:"worktree_path,omitempty"`
}

func (v *VendorSessionView) setTeamLink(link vendorstore.TeamLink) {
	v.TeamID, v.LeadSessionID, v.RoleName = link.TeamID, link.LeadSessionID, link.RoleName
}

func (v *VendorSessionView) setActivity(a vendor.Activity) {
	v.Activity, v.ActivityThinkingTokens = a.Name, a.ThinkingTokens
	v.SubagentParentItemID, v.SubagentEvents = a.SubagentParentItemID, a.SubagentEvents
	v.BackgroundAgents = a.BackgroundAgents
}
