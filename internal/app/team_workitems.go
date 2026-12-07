package app

// TH-12 team work items: the tool fields of fugue_team_propose and
// fugue_team_amend, the proposal card chip data, and the deferred links.
// Naming items is a link declaration inside a call the agent already makes,
// never a status write (task-hub TH-02): nothing links until the user
// approves the card, and the team-task link to a session lands when that
// session starts.

import (
	"context"
	"errors"
	"log/slog"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/workitems"
	"github.com/syurodev/fugue/internal/workspace"
)

// teamWorkItemLinks applies the deferred TH-12 links and resolves the chip
// data of named keys. Resolution is best-effort: a key that cannot resolve
// yet (unknown project, ambiguous, no single configured site) is skipped and
// logged, and never fails the decision or the dispatch that triggered it.
type teamWorkItemLinks struct {
	store  *workitems.Store
	config func(ctx context.Context, workspaceID string) (workspace.EffectiveConfig, error)
}

func newTeamWorkItemLinks(store *workitems.Store, config func(ctx context.Context, workspaceID string) (workspace.EffectiveConfig, error)) *teamWorkItemLinks {
	return &teamWorkItemLinks{store: store, config: config}
}

// wireTeamWorkItemLinks connects the TH-12 deferred work item linker and
// chip resolver to the team proposal and tasks services.
func (hp *HostProcess) wireTeamWorkItemLinks() {
	hp.rt.teamItems = newTeamWorkItemLinks(hp.rt.workitems, func(linkCtx context.Context, workspaceID string) (workspace.EffectiveConfig, error) {
		eff, _, cfgErr := hp.rt.workspaces.domain.GetEffectiveConfig(linkCtx, workspaceID, nil)
		if cfgErr != nil {
			return eff, errcode.Wrap(errcode.Internal, "load effective workspace config", cfgErr)
		}
		return eff, nil
	})
	hp.rt.teamProposals.SetWorkItemLinks(hp.rt.teamItems)
	hp.rt.tasksService.SetWorkItemLinks(hp.rt.teamItems)
}

// errWorkItemSkipped marks a named key that cannot resolve to a work item
// yet. The caller logs its error code with the team ID and moves on.
var errWorkItemSkipped = errors.New("work item not resolvable")

// normalizeWorkItemRef accepts one TH-12 reference: a Jira browse URL on a
// configured site (normalized to its key), a Jira key, or a local board key
// (1–6 char prefix, e.g. "F-1"). An unknown project is accepted here and warned
// on the card.
func normalizeWorkItemRef(raw string, sites []string) (string, error) {
	ref := strings.TrimSpace(raw)
	if ref == "" {
		return "", errcode.New(errcode.InvalidArgument, "a work item reference is empty")
	}
	if site, key, ok := workitems.ParseBrowseURL(ref); ok {
		if !hasConfiguredSite(sites, site) {
			return "", errcode.New(errcode.InvalidArgument, "the Jira site of the work item URL is not configured; use a key or configure the site")
		}
		return key, nil
	}
	if err := workitems.ValidateItemKey(ref); err != nil {
		return "", errcode.New(errcode.InvalidArgument, "a work item must be a Jira key (PROJ-123), a Jira browse URL, or a local item key")
	}
	return ref, nil
}

// normalizeWorkItemRefs normalizes and deduplicates a TH-12 reference list,
// preserving first-use order. The error is typed invalid_argument with a
// fixed reason, so the proposing model can fix the value and call again.
func normalizeWorkItemRefs(refs, sites []string) ([]string, error) {
	out := make([]string, 0, len(refs))
	seen := make(map[string]struct{}, len(refs))
	for _, raw := range refs {
		key, err := normalizeWorkItemRef(raw, sites)
		if err != nil {
			return nil, err
		}
		if _, dup := seen[key]; dup {
			continue
		}
		seen[key] = struct{}{}
		out = append(out, key)
	}
	if len(out) > teams.MaxProposalWorkItems {
		return nil, errcode.New(errcode.InvalidArgument, "at most 16 work items per proposal")
	}
	return out, nil
}

// validateNormalizedWorkItemKeys re-checks the shape of keys that arrive
// through an approved edit document: valid Jira or local keys only, typed
// invalid_argument otherwise.
func validateNormalizedWorkItemKeys(keys []string) error {
	for _, key := range keys {
		if key == "" {
			continue
		}
		if err := workitems.ValidateItemKey(key); err != nil {
			return errcode.New(errcode.InvalidArgument, "work item key in edits must be a valid Jira key or local item key")
		}
	}
	return nil
}

// resolveItemID resolves a normalized key to a work item: a local item of the
// workspace first, then a Jira item on any site, then — per the trusted
// creation ladder (task-hub §5) — a Jira item when the project is known and
// exactly one site is configured. Everything else skips.
func (t *teamWorkItemLinks) resolveItemID(ctx context.Context, workspaceID, key string) (string, error) {
	local, err := t.store.FindLocalByKey(ctx, workspaceID, key)
	if err != nil {
		return "", wrapWorkitemsErr("find local work item by key", err)
	}
	if len(local) == 1 {
		return local[0].ItemID, nil
	}
	if len(local) > 1 || workitems.ValidateJiraKey(key) != nil {
		return "", errWorkItemSkipped
	}
	return t.resolveJiraItemID(ctx, workspaceID, key)
}

func (t *teamWorkItemLinks) resolveJiraItemID(ctx context.Context, workspaceID, key string) (string, error) {
	jira, err := t.store.FindJiraByKey(ctx, key)
	if err != nil {
		return "", wrapWorkitemsErr("find jira work item by key", err)
	}
	if len(jira) == 1 {
		return jira[0].ItemID, nil
	}
	if len(jira) > 1 {
		return "", errWorkItemSkipped
	}
	eff, creatable, err := t.jiraCreatable(ctx, workspaceID, key)
	if err != nil {
		return "", err
	}
	if !creatable {
		return "", errWorkItemSkipped
	}
	item, _, err := t.store.GetOrCreateJiraItem(ctx, workspaceID, eff.Workitems.Jira.Sites[0], key)
	if err != nil {
		return "", wrapWorkitemsErr("get or create jira work item", err)
	}
	return item.ItemID, nil
}

// jiraCreatable reports whether the trusted creation ladder (task-hub §5)
// would create the Jira item of key: its project is known and exactly one site
// is configured. It returns the workspace configuration it read.
func (t *teamWorkItemLinks) jiraCreatable(ctx context.Context, workspaceID, key string) (workspace.EffectiveConfig, bool, error) {
	eff, err := t.config(ctx, workspaceID)
	if err != nil {
		return eff, false, err
	}
	known, err := t.store.KnownProjects(ctx, eff.Workitems.Jira.Projects)
	if err != nil {
		return eff, false, wrapWorkitemsErr("load known jira projects", err)
	}
	return eff, known.Has(workitems.ProjectFromKey(key)) && len(eff.Workitems.Jira.Sites) == 1, nil
}

// resolvable reports whether approving the team would link key: the same
// ladder as resolveItemID, but it never creates an item, so the propose-time
// check has no side effect (FUG-218).
func (t *teamWorkItemLinks) resolvable(ctx context.Context, workspaceID, key string) (bool, error) {
	local, err := t.store.FindLocalByKey(ctx, workspaceID, key)
	if err != nil {
		return false, wrapWorkitemsErr("find local work item by key", err)
	}
	if len(local) == 1 {
		return true, nil
	}
	isJira := workitems.ValidateJiraKey(key) == nil
	if len(local) > 1 || !isJira {
		return false, nil
	}
	jira, err := t.store.FindJiraByKey(ctx, key)
	if err != nil {
		return false, wrapWorkitemsErr("find jira work item by key", err)
	}
	if len(jira) > 0 {
		return len(jira) == 1, nil
	}
	_, creatable, err := t.jiraCreatable(ctx, workspaceID, key)
	return creatable, err
}

// linkTeamItem links one named key to the team with the TH-12 source of the
// declaration: team_proposal for the team-level list, team_task for a task's
// item. A dismissed link stays dismissed (TH-04): the store keeps it.
func (t *teamWorkItemLinks) linkTeamItem(ctx context.Context, workspaceID, teamID, key string, source workitems.LinkSource) {
	itemID, err := t.resolveItemID(ctx, workspaceID, key)
	if err != nil {
		t.logSkip(ctx, teamID, err)
		return
	}
	_, err = t.store.LinkItem(ctx, &workitems.LinkInput{
		ItemID: itemID, TargetKind: workitems.TargetTeam, TargetRef: teamID,
		Source: source, State: workitems.LinkStateLinked,
	})
	if err != nil {
		slog.WarnContext(ctx, "linking the team work item failed",
			"team_id", teamID, "error_code", string(errcode.CodeOf(wrapWorkitemsErr("link work item", err))))
	}
}

// linkTaskSession links a started task session to the task's work item
// (TH-12), so the work item detail shows the session running it.
func (t *teamWorkItemLinks) linkTaskSession(ctx context.Context, workspaceID, teamID, key, sessionID string) {
	if key == "" || sessionID == "" {
		return
	}
	itemID, err := t.resolveItemID(ctx, workspaceID, key)
	if err != nil {
		t.logSkip(ctx, teamID, err)
		return
	}
	_, err = t.store.LinkItem(ctx, &workitems.LinkInput{
		ItemID: itemID, TargetKind: workitems.TargetSession, TargetRef: sessionID,
		Source: workitems.LinkSourceTeamTask, State: workitems.LinkStateLinked,
	})
	if err != nil {
		slog.WarnContext(ctx, "linking the task session work item failed",
			"team_id", teamID, "session_id", sessionID, "error_code", string(errcode.CodeOf(wrapWorkitemsErr("link work item", err))))
	}
}

func (t *teamWorkItemLinks) logSkip(ctx context.Context, teamID string, err error) {
	if errors.Is(err, errWorkItemSkipped) {
		slog.WarnContext(ctx, "the team's work item is not resolvable yet", "team_id", teamID, "error_code", string(errcode.InvalidArgument))
		return
	}
	slog.WarnContext(ctx, "resolving the team's work item failed", "team_id", teamID, "error_code", string(errcode.CodeOf(err)))
}

// applyTeamPlanLinks applies the decided plan's TH-12 links after the decision
// transaction committed: team-level items with source=team_proposal, task
// items with source=team_task. Best-effort, like every post-decision effect.
func (t *teamWorkItemLinks) applyTeamPlanLinks(ctx context.Context, workspaceID, teamID string, plan *teams.ProposalInput) {
	if t == nil || t.store == nil || plan == nil {
		return
	}
	for _, key := range plan.WorkItems {
		t.linkTeamItem(ctx, workspaceID, teamID, key, workitems.LinkSourceTeamProposal)
	}
	for i := range plan.Tasks {
		if key := plan.Tasks[i].WorkItem; key != "" {
			t.linkTeamItem(ctx, workspaceID, teamID, key, workitems.LinkSourceTeamTask)
		}
	}
}

// amendTaskWorkItems lists the work items of the tasks an approved amend adds.
func amendTaskWorkItems(addTasks []teams.ProposedTask) []string {
	out := make([]string, 0, len(addTasks))
	for i := range addTasks {
		if key := addTasks[i].WorkItem; key != "" {
			out = append(out, key)
		}
	}
	return out
}

// normalizeTeamWorkItemArgs normalizes the TH-12 fields the propose and
// amend tools accept, in place: browse URLs become keys, duplicates drop,
// and a malformed value is refused invalid_argument with a fixed reason so
// the model can fix it and call again. An unknown project passes and is
// warned on the card.
func normalizeTeamWorkItemArgs(items *[]string, tasks []teams.ProposedTask, sites []string) error {
	keys, err := normalizeWorkItemRefs(*items, sites)
	if err != nil {
		return err
	}
	*items = keys
	for i := range tasks {
		t := &tasks[i]
		if t.WorkItem == "" {
			continue
		}
		key, nErr := normalizeWorkItemRef(t.WorkItem, sites)
		if nErr != nil {
			return nErr
		}
		t.WorkItem = key
	}
	return nil
}

// knownProjectsFor builds the known project set of a workspace for the
// unknown-project chip flag: configured projects, projects of existing Jira
// items, and the workspace's local board prefix (task-hub §5.1).
func (t *teamWorkItemLinks) knownProjectsFor(ctx context.Context, ws *workspace.Workspace, eff *workspace.EffectiveConfig) (*workitems.KnownProjects, error) {
	known, err := t.store.KnownProjects(ctx, eff.Workitems.Jira.Projects)
	if err != nil {
		return nil, wrapWorkitemsErr("load known projects", err)
	}
	if b, bErr := t.store.GetBoard(ctx, ws.ID); bErr == nil && b.KeyPrefix != "" {
		known.Add(b.KeyPrefix)
	} else if eff.Tasks.KeyPrefix != "" {
		known.Add(eff.Tasks.KeyPrefix)
	} else {
		known.Add(workitems.DefaultKeyPrefix(ws.Name))
	}
	return known, nil
}

// proposalWorkItemWarnings returns the TH-12 unknown-project warnings for a
// proposal's team-level and per-task work items.
func (s *TeamProposalService) proposalWorkItemWarnings(ctx context.Context, workspaceID string, eff *workspace.EffectiveConfig, input *teams.ProposalInput) []teams.Warning {
	if s.items == nil || s.workspaces == nil || input == nil {
		return nil
	}
	keys := collectProposalWorkItemKeys(input)
	if len(keys) == 0 {
		return nil
	}
	ws, err := s.workspaces.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return nil
	}
	return s.items.workItemWarnings(ctx, ws, eff, keys)
}

func collectProposalWorkItemKeys(input *teams.ProposalInput) []string {
	seen := make(map[string]struct{}, len(input.WorkItems)+len(input.Tasks))
	out := make([]string, 0, len(input.WorkItems)+len(input.Tasks))
	add := func(key string) {
		if key == "" {
			return
		}
		if _, ok := seen[key]; ok {
			return
		}
		seen[key] = struct{}{}
		out = append(out, key)
	}
	for _, key := range input.WorkItems {
		add(key)
	}
	for i := range input.Tasks {
		add(input.Tasks[i].WorkItem)
	}
	return out
}

// workItemWarnings returns the TH-12 card warnings for the proposal's named
// keys: an unknown Jira project is accepted but flagged (§5.3).
func (t *teamWorkItemLinks) workItemWarnings(ctx context.Context, ws *workspace.Workspace, eff *workspace.EffectiveConfig, keys []string) []teams.Warning {
	if t == nil || t.store == nil || len(keys) == 0 {
		return nil
	}
	known, err := t.knownProjectsFor(ctx, ws, eff)
	if err != nil {
		slog.WarnContext(ctx, "loading known projects for the proposal warnings failed",
			"workspace_id", ws.ID, "error_code", string(errcode.CodeOf(err)))
		return nil
	}
	var out []teams.Warning
	for _, key := range keys {
		project := workitems.ProjectFromKey(key)
		if !known.Has(project) {
			out = append(out, teams.Warning{Code: teams.WarnWorkItemUnknownProject, Detail: "project " + project + " of work item " + key + " is not known"})
			continue
		}
		if ok, rErr := t.resolvable(ctx, ws.ID, key); rErr == nil && !ok {
			out = append(out, teams.Warning{Code: teams.WarnWorkItemUnresolvable, Detail: "work item " + key + " cannot be linked when the team is approved"})
		}
	}
	return out
}

// chipOf resolves the card chip data of one named key: the item's kind,
// status category and title when an item exists, and the unknown-project
// flag from the workspace's known projects. includeTitle gates the sealed
// title behind the vault state of the caller.
func (t *teamWorkItemLinks) chipOf(ctx context.Context, ws *workspace.Workspace, known *workitems.KnownProjects, key string, includeTitle bool) TeamWorkItemView {
	chip := TeamWorkItemView{Key: key}
	local, err := t.store.FindLocalByKey(ctx, ws.ID, key)
	if err != nil {
		return chip
	}
	matches := local
	if len(matches) == 0 {
		if jira, jErr := t.store.FindJiraByKey(ctx, key); jErr == nil {
			matches = jira
		}
	}
	if len(matches) == 1 {
		if item, gErr := t.store.GetWorkItem(ctx, matches[0].ItemID); gErr == nil {
			chip.Kind = item.Kind
			chip.StatusCategory = item.StatusCategory
			if includeTitle {
				chip.Title = item.Title
			}
			return chip
		}
	}
	chip.UnknownProject = !known.Has(workitems.ProjectFromKey(key))
	if !chip.UnknownProject {
		ok, rErr := t.resolvable(ctx, ws.ID, key)
		chip.Unresolvable = rErr == nil && !ok
	}
	return chip
}
