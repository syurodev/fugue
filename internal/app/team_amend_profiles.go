package app

// An approved amendment that changes a role's model or effort is the user's
// latest word on the sessions that already hold the role: it is written into
// their records, which resume, follow-up and recovery read. A later switch on
// one session writes over it (vendor-runtime §7.2).

import (
	"context"
	"log/slog"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
)

// profileChange is what one role edit changes; nil leaves a value alone.
type profileChange struct {
	vendor        string
	model, effort *string
}

// sessionProfileWriter writes a decided model or effort into a session record.
type sessionProfileWriter interface {
	recordProfile(ctx context.Context, sessionID string, model, effort *string) error
}

// profileChanges keeps, by role name, only what differs from the role in force.
func profileChanges(edits []teams.RoleEdit, resolved map[string]teams.Role) map[string]profileChange {
	out := map[string]profileChange{}
	for i := range edits {
		e := &edits[i]
		role, ok := resolved[e.Name]
		if !ok {
			continue
		}
		change := profileChange{vendor: string(role.Vendor)}
		if e.Vendor != "" {
			change.vendor = string(e.Vendor)
		}
		change.model, change.effort = changedModel(e, &role), changedEffort(e, &role)
		if change.model != nil || change.effort != nil {
			out[e.Name] = change
		}
	}
	return out
}

func changedModel(e *teams.RoleEdit, role *teams.Role) *string {
	if e.Model == "" || e.Model == role.Model {
		return nil
	}
	model := e.Model
	return &model
}

func changedEffort(e *teams.RoleEdit, role *teams.Role) *string {
	cleared := e.ClearEffort && role.Effort != ""
	if !cleared && (e.Effort == "" || e.Effort == role.Effort) {
		return nil
	}
	effort := string(e.Effort)
	return &effort
}

// recordAmendedProfiles writes the changes into the existing sessions of the
// edited roles. The amendment is already committed, so a failure is logged.
func (s *TeamProposalService) recordAmendedProfiles(ctx context.Context, teamID string, changes map[string]profileChange) {
	if len(changes) == 0 || s.profiles == nil {
		return
	}
	ctx = context.WithoutCancel(ctx)
	_, tasks, err := s.store.TeamSnapshot(ctx, teamID)
	if err != nil {
		s.warnProfileRecord(ctx, teamID, "", err)
		return
	}
	roles := make(map[string]string, len(tasks))
	for i := range tasks {
		roles[tasks[i].TaskID] = tasks[i].CatalogRole
	}
	sessions, _, err := s.store.SessionList(ctx)
	if err != nil {
		s.warnProfileRecord(ctx, teamID, "", err)
		return
	}
	for i := range sessions {
		info := &sessions[i]
		if info.TeamID != teamID || info.TaskID == "" {
			continue
		}
		change, ok := changes[roles[info.TaskID]]
		// A session of another vendor cannot take the new values.
		if !ok || change.vendor != info.Vendor {
			continue
		}
		if err := s.profiles.recordProfile(ctx, info.ID, change.model, change.effort); err != nil {
			s.warnProfileRecord(ctx, teamID, info.ID, err)
		}
	}
}

func (s *TeamProposalService) warnProfileRecord(ctx context.Context, teamID, sessionID string, err error) {
	slog.WarnContext(ctx, "recording an amended role profile failed",
		"team_id", teamID, "session_id", sessionID, "code", errcode.CodeOf(err))
}
