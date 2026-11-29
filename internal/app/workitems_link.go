package app

import (
	"context"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/workitems"
)

// LinkWorkItem resolves an item_id, key, or Jira browse URL and creates a manual link.
func (s *WorkitemsService) LinkWorkItem(ctx context.Context, cmd *LinkWorkItemCommand) (workitems.Link, error) {
	if cmd == nil {
		return workitems.Link{}, errcode.New(errcode.InvalidArgument, "link work item command is required")
	}
	if err := requireWorkitemsLocalPrincipal(cmd.Principal); err != nil {
		return workitems.Link{}, err
	}
	itemID, err := s.resolveLinkTargetItemID(ctx, cmd)
	if err != nil {
		return workitems.Link{}, err
	}
	lnk, err := s.store.LinkItem(ctx, &workitems.LinkInput{
		ItemID:     itemID,
		TargetKind: cmd.TargetKind,
		TargetRef:  cmd.TargetRef,
		Source:     workitems.LinkSourceManual,
		State:      workitems.LinkStateLinked,
	})
	return lnk, wrapWorkitemsErr("link work item", err)
}

func (s *WorkitemsService) resolveLinkTargetItemID(ctx context.Context, cmd *LinkWorkItemCommand) (string, error) {
	switch {
	case cmd.ItemID != "":
		if _, err := s.store.GetWorkItem(ctx, cmd.ItemID); err != nil {
			return "", wrapWorkitemsErr("get work item", err)
		}
		return cmd.ItemID, nil
	case cmd.URL != "":
		return s.resolveByURL(ctx, cmd.WorkspaceID, cmd.URL)
	case cmd.Key != "":
		return s.resolveByKey(ctx, cmd.WorkspaceID, cmd.Key)
	default:
		return "", errcode.New(errcode.InvalidArgument, "one of item_id, key, or url is required")
	}
}

func (s *WorkitemsService) resolveByURL(ctx context.Context, workspaceID, rawURL string) (string, error) {
	site, key, ok := workitems.ParseBrowseURL(rawURL)
	if !ok {
		return "", errcode.New(errcode.WorkitemsInvalidKey, "invalid Jira browse URL")
	}
	if strings.TrimSpace(workspaceID) == "" {
		return "", errcode.New(errcode.InvalidArgument, "workspace_id is required when linking by URL")
	}
	eff, _, err := s.workspaces.domain.GetEffectiveConfig(ctx, workspaceID, nil)
	if err != nil {
		return "", publicWorkspaceError(err)
	}
	if !hasConfiguredSite(eff.Workitems.Jira.Sites, site) {
		return "", errcode.New(errcode.WorkitemsInvalidKey, "Jira site "+site+" is not configured")
	}
	item, _, err := s.store.GetOrCreateJiraItem(ctx, workspaceID, site, key)
	if err != nil {
		return "", wrapWorkitemsErr("get or create jira work item", err)
	}
	return item.ItemID, nil
}

func (s *WorkitemsService) resolveByKey(ctx context.Context, workspaceID, rawKey string) (string, error) {
	key := strings.TrimSpace(rawKey)
	if id, found, err := s.resolveExistingKey(ctx, workspaceID, key); err != nil || found {
		return id, err
	}
	return s.createJiraByKey(ctx, workspaceID, key)
}

func (s *WorkitemsService) resolveExistingKey(ctx context.Context, workspaceID, key string) (string, bool, error) {
	localMatches, err := s.store.FindLocalByKey(ctx, workspaceID, key)
	if err != nil {
		return "", false, wrapWorkitemsErr("find local work item by key", err)
	}
	if len(localMatches) == 1 {
		return localMatches[0].ItemID, true, nil
	}
	if len(localMatches) > 1 {
		return "", false, errcode.New(errcode.WorkitemsInvalidKey, "ambiguous local board key across workspaces; specify workspace_id")
	}
	if kErr := workitems.ValidateJiraKey(key); kErr != nil {
		return "", false, wrapWorkitemsErr("validate jira key", kErr)
	}
	jiraMatches, err := s.store.FindJiraByKey(ctx, key)
	if err != nil {
		return "", false, wrapWorkitemsErr("find jira work item by key", err)
	}
	if len(jiraMatches) == 1 {
		return jiraMatches[0].ItemID, true, nil
	}
	if len(jiraMatches) > 1 {
		return "", false, errcode.New(errcode.WorkitemsInvalidKey, "key matches Jira items on multiple sites; provide the browse URL")
	}
	return "", false, nil
}

func (s *WorkitemsService) createJiraByKey(ctx context.Context, workspaceID, key string) (string, error) {
	if strings.TrimSpace(workspaceID) == "" {
		return "", errcode.New(errcode.InvalidArgument, "workspace_id is required when creating a Jira work item by key")
	}
	eff, _, err := s.workspaces.domain.GetEffectiveConfig(ctx, workspaceID, nil)
	if err != nil {
		return "", publicWorkspaceError(err)
	}
	known, err := s.store.KnownProjects(ctx, eff.Workitems.Jira.Projects)
	if err != nil {
		return "", wrapWorkitemsErr("load known jira projects", err)
	}
	if !known.Has(workitems.ProjectFromKey(key)) {
		return "", errcode.New(errcode.WorkitemsInvalidKey, "unknown Jira project; provide the browse URL or configure the project")
	}
	if len(eff.Workitems.Jira.Sites) != 1 {
		return "", errcode.New(errcode.WorkitemsInvalidKey, "cannot determine Jira site from key; provide the browse URL")
	}
	item, _, err := s.store.GetOrCreateJiraItem(ctx, workspaceID, eff.Workitems.Jira.Sites[0], key)
	if err != nil {
		return "", wrapWorkitemsErr("get or create jira work item", err)
	}
	return item.ItemID, nil
}

func hasConfiguredSite(sites []string, target string) bool {
	for _, s := range sites {
		if strings.EqualFold(strings.TrimSpace(s), target) {
			return true
		}
	}
	return false
}
