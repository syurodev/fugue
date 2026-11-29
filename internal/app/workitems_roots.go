package app

import (
	"context"
	"path/filepath"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/workitems"
	"github.com/syurodev/fugue/internal/workspace"
)

// SetWorkItemRoots validates the full root list, adds missing roots through
// workspace.Service.AddRoot, and then sets the work item's roots.
func (s *WorkitemsService) SetWorkItemRoots(ctx context.Context, cmd *SetWorkItemRootsCommand) (workitems.WorkItem, error) {
	if cmd == nil {
		return workitems.WorkItem{}, errcode.New(errcode.InvalidArgument, "set work item roots command is required")
	}
	if err := requireWorkitemsLocalPrincipal(cmd.Principal); err != nil {
		return workitems.WorkItem{}, err
	}
	item, err := s.store.GetWorkItem(ctx, cmd.ItemID)
	if err != nil {
		return workitems.WorkItem{}, wrapWorkitemsErr("get work item", err)
	}
	if item.Revision != cmd.ExpectedRevision {
		return workitems.WorkItem{}, errcode.New(errcode.WorkitemsRevisionConflict, "work item revision conflict")
	}
	ws, err := s.workspaces.domain.GetWorkspace(ctx, item.WorkspaceID)
	if err != nil {
		return workitems.WorkItem{}, publicWorkspaceError(err)
	}
	missing, rootNames, err := validateWorkItemRootInputs(ws, cmd.Roots)
	if err != nil {
		return workitems.WorkItem{}, err
	}
	currentHash := ws.ConfigHash
	for _, r := range missing {
		updatedWS, addErr := s.workspaces.AddRoot(ctx, cmd.Principal, item.WorkspaceID, r.RootName, r.Path, r.Access, currentHash)
		if addErr != nil {
			return workitems.WorkItem{}, errcode.Wrap(errcode.CodeOf(addErr), "add root "+r.RootName, addErr)
		}
		currentHash = updatedWS.ConfigHash
	}
	updated, err := s.store.SetRoots(ctx, cmd.ItemID, cmd.ExpectedRevision, rootNames)
	return updated, wrapWorkitemsErr("set work item roots", err)
}

func validateWorkItemRootInputs(ws *workspace.Workspace, inputs []WorkItemRootInput) ([]WorkItemRootInput, []string, error) {
	existing := make(map[string]struct{}, len(ws.Roots))
	for _, r := range ws.Roots {
		existing[r.Name] = struct{}{}
	}
	seen := make(map[string]struct{}, len(inputs))
	names := make([]string, 0, len(inputs))
	var missing []WorkItemRootInput
	for _, in := range inputs {
		name := strings.TrimSpace(in.RootName)
		if name == "" {
			return nil, nil, errcode.New(errcode.InvalidArgument, "root_name is required")
		}
		if _, dup := seen[name]; dup {
			return nil, nil, errcode.New(errcode.InvalidArgument, "duplicate root_name: "+name)
		}
		seen[name] = struct{}{}
		names = append(names, name)
		if _, ok := existing[name]; ok {
			continue
		}
		validated, err := validateMissingRootInput(name, in.Path, in.Access)
		if err != nil {
			return nil, nil, err
		}
		missing = append(missing, validated)
	}
	return missing, names, nil
}

func validateMissingRootInput(name, rawPath, rawAccess string) (WorkItemRootInput, error) {
	p := strings.TrimSpace(rawPath)
	if p == "" {
		return WorkItemRootInput{}, errcode.New(errcode.WorkitemsRootNotInWorkspace, "root "+name+" is not in the work item's workspace")
	}
	if !filepath.IsAbs(p) {
		return WorkItemRootInput{}, errcode.New(errcode.InvalidArgument, "missing root "+name+" requires an absolute path")
	}
	access := strings.TrimSpace(rawAccess)
	if access == "" {
		access = string(workspace.AccessReadWrite)
	}
	if access != string(workspace.AccessReadOnly) && access != string(workspace.AccessReadWrite) {
		return WorkItemRootInput{}, errcode.New(errcode.InvalidArgument, "root access must be ro or rw")
	}
	return WorkItemRootInput{RootName: name, Path: p, Access: access}, nil
}
