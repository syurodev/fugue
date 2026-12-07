package app

// The TH-12 chip resolution of GetTeam: one workspace read per GetTeam call
// (the workspace, its effective configuration and its known projects), then
// a chip view per named key for the card header and the task nodes. Titles
// follow the caller's vault state and are cleared again when the lock lands
// mid-read.

import (
	"context"

	"github.com/syurodev/fugue/internal/workitems"
	"github.com/syurodev/fugue/internal/workspace"
)

// teamChipContext resolves the workspace chip data of one GetTeam read once:
// the workspace, its effective configuration and its known projects. Nil
// when the work item store is not wired (direct-service tests).
type teamChipContext struct {
	links *teamWorkItemLinks
	ws    *workspace.Workspace
	eff   *workspace.EffectiveConfig
	known *workitems.KnownProjects
}

func (s *TasksService) teamChipContext(ctx context.Context, workspaceID string) *teamChipContext {
	if s.workItemLinks == nil || s.workItemLinks.store == nil || s.workspaces == nil {
		return nil
	}
	ws, err := s.workspaces.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return nil
	}
	eff, _, err := s.workspaces.GetEffectiveConfig(ctx, workspaceID, nil)
	if err != nil {
		return nil
	}
	known, err := s.workItemLinks.knownProjectsFor(ctx, ws, &eff)
	if err != nil {
		return nil
	}
	return &teamChipContext{links: s.workItemLinks, ws: ws, eff: &eff, known: known}
}

// teamWorkItemChips resolves the chip views of the proposal's team-level
// keys; a key the resolution cannot answer still yields its key-only chip.
func (s *TasksService) teamWorkItemChips(ctx context.Context, workspaceID string, keys []string) []TeamWorkItemView {
	chips := s.teamChipContext(ctx, workspaceID)
	out := make([]TeamWorkItemView, 0, len(keys))
	for _, key := range keys {
		out = append(out, s.teamWorkItemChipView(ctx, chips, key))
	}
	return out
}

func (s *TasksService) teamWorkItemChipView(ctx context.Context, chips *teamChipContext, key string) TeamWorkItemView {
	if chips == nil {
		return TeamWorkItemView{Key: key}
	}
	return chips.links.chipOf(ctx, chips.ws, chips.known, key, true)
}

// taskWorkItemChip resolves one task's named item; the title follows the
// vault state the caller already established (unlocked here, and cleared
// again by clearSealedTeamView when the lock lands mid-read).
func (s *TasksService) taskWorkItemChip(ctx context.Context, chips *teamChipContext, key string) *TeamWorkItemView {
	chip := s.teamWorkItemChipView(ctx, chips, key)
	return &chip
}
