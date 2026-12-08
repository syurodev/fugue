package app

import (
	"context"
	"encoding/json"
	"slices"

	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// memberMode is the pair of modes a member session starts with: the Fugue
// approval mode of its own tools and the vendor's native permission mode.
type memberMode struct {
	Approval string
	// Native is a vendor permission mode name, or empty to keep the vendor's
	// own default. The member's vendor may not offer it, so the session start
	// checks it against that vendor's allowlist.
	Native string
}

// memberModeFor decides how a member of the lead's team runs (orchestration
// §5.3). A read role always plans: a reviewer must not write, whatever the
// lead runs. A write role inherits the lead's modes as they are at task start.
// The lead's plan mode is not inherited, because a writer that plans cannot do
// its task; an unknown or unusable lead mode falls back to the per-role
// default (Q-120). Nothing here is allow-always.
func memberModeFor(lead *vendorstore.Session, permission string) memberMode {
	if permission != string(teams.PermissionWrite) {
		return memberMode{Approval: vendorstore.ApprovalPlan}
	}
	out := memberMode{Approval: vendorstore.ApprovalAsk}
	if lead == nil {
		return out
	}
	if slices.Contains([]string{vendorstore.ApprovalAsk, vendorstore.ApprovalAuto, vendorstore.ApprovalFull}, lead.ApprovalMode) {
		out.Approval = lead.ApprovalMode
	}
	if lead.PermissionMode != nativePlanMode {
		out.Native = lead.PermissionMode
	}
	return out
}

// nativePlanMode is the vendors' own name for their read-only planning mode.
const nativePlanMode = "plan"

// usableNativeMode returns mode when the member's vendor allows it, else empty:
// the lead may run a different vendor, whose mode names mean nothing here.
func usableNativeMode(allowed []string, mode string) string {
	if slices.Contains(allowed, mode) {
		return mode
	}
	return ""
}

// populateMemberModes fills the lead's modes and each task's role permission
// of a proposed team, so the card can show the mode each member will run in.
// A lead that cannot be read or a catalog that cannot be loaded leaves the
// fields empty and the card shows the per-role default.
func (s *TasksService) populateMemberModes(ctx context.Context, view *TeamView, rec *vendorstore.TeamRecord) {
	if lead, err := s.store.Snapshot(ctx, rec.SessionID); err == nil {
		view.LeadApprovalMode, view.LeadPermissionMode = lead.ApprovalMode, lead.PermissionMode
	}
	permissions := s.proposedRolePermissions(ctx, rec)
	for i := range view.Tasks {
		view.Tasks[i].Permission = permissions[view.Tasks[i].CatalogRole]
	}
}

// proposedRolePermissions maps role names to their permission: the workspace
// catalog's, which wins, then the proposal's own new roles.
func (s *TasksService) proposedRolePermissions(ctx context.Context, rec *vendorstore.TeamRecord) map[string]string {
	out := make(map[string]string)
	if raw, found, err := s.store.OpenTeamProposedPayload(ctx, rec.TeamID); err == nil && found {
		var prop teams.ProposalInput
		if json.Unmarshal(raw, &prop) == nil {
			for i := range prop.Roles {
				out[prop.Roles[i].Name] = string(prop.Roles[i].Permission)
			}
		}
	}
	if s.workspaces == nil {
		return out
	}
	if eff, _, err := s.workspaces.GetEffectiveConfig(ctx, rec.WorkspaceID, nil); err == nil {
		for i := range eff.Roles {
			out[eff.Roles[i].Name] = eff.Roles[i].Permission
		}
	}
	return out
}
