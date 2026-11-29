package app

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"path/filepath"
	"strings"
	"sync"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workitems"
	"github.com/syurodev/fugue/internal/workspace"
)

const workitemsDedupCapacity = 1024

// CreateLocalWorkItemCommand carries the fields for CreateLocalWorkItem.
type CreateLocalWorkItemCommand struct {
	Principal      string
	CommandID      string
	WorkspaceID    string
	Title          string
	StatusCategory workitems.StatusCategory
}

// LinkWorkItemCommand carries the fields for LinkWorkItem.
type LinkWorkItemCommand struct {
	Principal   string
	WorkspaceID string
	ItemID      string
	Key         string
	URL         string
	TargetKind  workitems.LinkTargetKind
	TargetRef   string
}

// WorkItemRootInput describes one root in SetWorkItemRoots.
type WorkItemRootInput struct {
	RootName string
	Path     string
	Access   string
}

// SetWorkItemRootsCommand carries the fields for SetWorkItemRoots.
type SetWorkItemRootsCommand struct {
	Principal        string
	ItemID           string
	ExpectedRevision uint64
	Roots            []WorkItemRootInput
}

type workitemCreateDedupEntry struct {
	fingerprint string
	done        chan struct{}
	itemID      string
	err         error
}

type workitemsRootChecker struct {
	workspaces *workspace.Service
}

func (c *workitemsRootChecker) HasRoot(ctx context.Context, workspaceID, rootName string) (bool, error) {
	if c.workspaces == nil {
		return false, errcode.New(errcode.FailedPrecondition, "workspace service is not configured")
	}
	ws, err := c.workspaces.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return false, publicWorkspaceError(err)
	}
	for _, r := range ws.Roots {
		if r.Name == rootName {
			return true, nil
		}
	}
	return false, nil
}

// WorkitemsStore returns the work items owner store wired into the host runtime.
func (rt *HostRuntime) WorkitemsStore() (*workitems.Store, error) {
	if rt.workitems == nil {
		return nil, errcode.New(errcode.Unavailable, "the work items store is unavailable")
	}
	return rt.workitems, nil
}

// WorkitemsService returns the Host API application service for work items.
func (rt *HostRuntime) WorkitemsService() (*WorkitemsService, error) {
	if rt.workitemsService == nil {
		return nil, errcode.New(errcode.Unavailable, "the work items service is unavailable")
	}
	return rt.workitemsService, nil
}

// WorkitemsService exposes task-hub work item operations to local Host API callers.
type WorkitemsService struct {
	store       *workitems.Store
	workspaces  *WorkspaceService
	transcripts *vendorstore.Store
	clk         clock.Clock

	mu       sync.Mutex
	dedup    map[string]*workitemCreateDedupEntry
	dedupOrd []string
}

// SetTranscriptStore attaches the vendorstore used to read linked session plans.
func (s *WorkitemsService) SetTranscriptStore(vs *vendorstore.Store) {
	s.mu.Lock()
	s.transcripts = vs
	s.mu.Unlock()
}

// NewWorkitemsService builds WorkitemsService and registers the durable workitems topic.
func NewWorkitemsService(
	store *workitems.Store,
	workspaces *WorkspaceService,
	hub *EventHub,
	clk clock.Clock,
) (*WorkitemsService, error) {
	if store == nil || workspaces == nil || hub == nil {
		return nil, errcode.New(errcode.InvalidArgument, "workitems service dependencies are required")
	}
	if clk == nil {
		clk = clock.Real{}
	}
	store.SetEventSink(&workitemsEventSink{hub: hub})
	if err := hub.RegisterDurable(TopicWorkitems, &workitemsTopic{store: store}); err != nil {
		return nil, err
	}
	return &WorkitemsService{
		store:      store,
		workspaces: workspaces,
		clk:        clk,
		dedup:      make(map[string]*workitemCreateDedupEntry),
	}, nil
}

func initWorkItems(hp *HostProcess, store *storage.Store, v *vault.Service, deps *HostDeps) error {
	wiStore, err := workitems.NewStore(store.DB(), v, deps.Clock, deps.IDs, &workitemsRootChecker{workspaces: hp.rt.workspaces.domain}, nil)
	if err != nil {
		if serr := store.Close(); serr != nil {
			return errcode.Wrap(errcode.Internal, "create workitems store", errors.Join(err, serr))
		}
		return errcode.Wrap(errcode.CodeOf(err), "create workitems store", err)
	}
	wiSvc, err := NewWorkitemsService(wiStore, hp.rt.workspaces, hp.rt.hub, deps.Clock)
	if err != nil {
		if serr := store.Close(); serr != nil {
			return errcode.Wrap(errcode.Internal, "create workitems service", errors.Join(err, serr))
		}
		return err
	}
	hp.rt.workitems = wiStore
	hp.rt.workitemsService = wiSvc
	return nil
}

func requireWorkitemsLocalPrincipal(principal string) error {
	if !IsLocalPrincipal(principal) {
		return errcode.New(errcode.PermissionDenied, "only local principals may access work items")
	}
	return nil
}

func wrapWorkitemsErr(action string, err error) error {
	if err == nil {
		return nil
	}
	return errcode.Wrap(errcode.CodeOf(err), action, err)
}

// ListWorkItems returns one page of work item summaries matching filter.
func (s *WorkitemsService) ListWorkItems(ctx context.Context, principal string, filter *workitems.ListFilter) (workitems.ListPage, error) {
	if err := requireWorkitemsLocalPrincipal(principal); err != nil {
		return workitems.ListPage{}, err
	}
	page, err := s.store.ListWorkItemsPage(ctx, filter)
	return page, wrapWorkitemsErr("list work items", err)
}

// GetWorkItem returns a single work item with linked session plans.
// Sealed fields and session plans are omitted while the vault is locked.
func (s *WorkitemsService) GetWorkItem(ctx context.Context, principal, itemID string) (WorkItemDetail, error) {
	if err := requireWorkitemsLocalPrincipal(principal); err != nil {
		return WorkItemDetail{}, err
	}
	item, err := s.store.GetWorkItem(ctx, itemID)
	if err != nil {
		return WorkItemDetail{}, wrapWorkitemsErr("get work item", err)
	}
	return WorkItemDetail{
		WorkItem:     item,
		SessionPlans: s.loadSessionPlans(ctx, &item),
	}, nil
}

// CreateLocalWorkItem creates a local work item with concurrency-safe command_id deduplication.
// Workspace name and tasks.key_prefix are resolved from the workspace service.
func (s *WorkitemsService) CreateLocalWorkItem(ctx context.Context, cmd *CreateLocalWorkItemCommand) (workitems.WorkItem, error) {
	if cmd == nil {
		return workitems.WorkItem{}, errcode.New(errcode.InvalidArgument, "create local work item command is required")
	}
	if err := requireWorkitemsLocalPrincipal(cmd.Principal); err != nil {
		return workitems.WorkItem{}, err
	}
	if cmd.CommandID == "" {
		return workitems.WorkItem{}, errcode.New(errcode.InvalidArgument, "command_id is required")
	}
	fp := createLocalFingerprint(cmd)

	replayed, hit, entry, err := s.acquireCreateDedup(ctx, cmd.CommandID, fp)
	if err != nil || hit {
		return replayed, err
	}

	item, createErr := s.createLocalItemUncached(ctx, cmd)
	s.finishCreateDedup(cmd.CommandID, entry, item.ItemID, createErr)
	if createErr != nil {
		return workitems.WorkItem{}, createErr
	}
	return item, nil
}

func (s *WorkitemsService) acquireCreateDedup(
	ctx context.Context,
	commandID, fp string,
) (workitems.WorkItem, bool, *workitemCreateDedupEntry, error) {
	s.mu.Lock()
	if prev, ok := s.dedup[commandID]; ok {
		s.mu.Unlock()
		if prev.fingerprint != fp {
			return workitems.WorkItem{}, false, nil, errcode.New(errcode.InvalidArgument, "command_id was already used for a different create work item command")
		}
		select {
		case <-prev.done:
		case <-ctx.Done():
			return workitems.WorkItem{}, false, nil, errcode.Wrap(errcode.CodeOf(ctx.Err()), "wait for create local work item", ctx.Err())
		}
		if prev.err != nil {
			return workitems.WorkItem{}, false, nil, prev.err
		}
		item, err := s.store.GetWorkItem(ctx, prev.itemID)
		return item, true, nil, wrapWorkitemsErr("replay create local work item", err)
	}
	entry := &workitemCreateDedupEntry{fingerprint: fp, done: make(chan struct{})}
	s.dedup[commandID] = entry
	s.mu.Unlock()
	return workitems.WorkItem{}, false, entry, nil
}

func (s *WorkitemsService) createLocalItemUncached(ctx context.Context, cmd *CreateLocalWorkItemCommand) (workitems.WorkItem, error) {
	if strings.TrimSpace(cmd.WorkspaceID) == "" {
		return workitems.WorkItem{}, errcode.New(errcode.InvalidArgument, "workspace_id is required")
	}
	eff, ws, err := s.workspaces.domain.GetEffectiveConfig(ctx, cmd.WorkspaceID, nil)
	if err != nil {
		return workitems.WorkItem{}, publicWorkspaceError(err)
	}
	item, err := s.store.CreateLocalItem(ctx, &workitems.CreateLocalInput{
		WorkspaceID:       cmd.WorkspaceID,
		WorkspaceName:     ws.Name,
		KeyPrefixOverride: eff.Tasks.KeyPrefix,
		Title:             cmd.Title,
		StatusCategory:    cmd.StatusCategory,
	})
	if err != nil {
		return workitems.WorkItem{}, wrapWorkitemsErr("create local work item", err)
	}
	return item, nil
}

func (s *WorkitemsService) finishCreateDedup(commandID string, entry *workitemCreateDedupEntry, itemID string, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err != nil {
		entry.err = err
		delete(s.dedup, commandID)
		close(entry.done)
		return
	}
	entry.itemID = itemID
	s.dedupOrd = append(s.dedupOrd, commandID)
	for len(s.dedupOrd) > workitemsDedupCapacity {
		oldest := s.dedupOrd[0]
		s.dedupOrd = s.dedupOrd[1:]
		delete(s.dedup, oldest)
	}
	close(entry.done)
}

// DismissLink marks a link as dismissed with source=manual.
func (s *WorkitemsService) DismissLink(
	ctx context.Context,
	principal, itemID string,
	targetKind workitems.LinkTargetKind,
	targetRef string,
) (workitems.Link, error) {
	if err := requireWorkitemsLocalPrincipal(principal); err != nil {
		return workitems.Link{}, err
	}
	lnk, err := s.store.DismissLink(ctx, workitems.DismissInput{
		ItemID:     itemID,
		TargetKind: targetKind,
		TargetRef:  targetRef,
	})
	return lnk, wrapWorkitemsErr("dismiss link", err)
}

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

// UpdateSteps replaces a work item's checklist steps with CAS.
func (s *WorkitemsService) UpdateSteps(
	ctx context.Context,
	principal, itemID string,
	expectedRevision uint64,
	steps []workitems.StepInput,
) (workitems.WorkItem, error) {
	if err := requireWorkitemsLocalPrincipal(principal); err != nil {
		return workitems.WorkItem{}, err
	}
	item, err := s.store.UpdateSteps(ctx, itemID, expectedRevision, steps)
	return item, wrapWorkitemsErr("update steps", err)
}

// UpdateNote updates a work item's markdown note with CAS.
func (s *WorkitemsService) UpdateNote(
	ctx context.Context,
	principal, itemID string,
	expectedRevision uint64,
	markdown string,
) (workitems.Note, error) {
	if err := requireWorkitemsLocalPrincipal(principal); err != nil {
		return workitems.Note{}, err
	}
	note, err := s.store.UpdateNote(ctx, itemID, expectedRevision, markdown)
	return note, wrapWorkitemsErr("update note", err)
}

// SetLocalStatus updates status_category for a local work item with CAS.
func (s *WorkitemsService) SetLocalStatus(
	ctx context.Context,
	principal, itemID string,
	expectedRevision uint64,
	status workitems.StatusCategory,
) (workitems.WorkItem, error) {
	if err := requireWorkitemsLocalPrincipal(principal); err != nil {
		return workitems.WorkItem{}, err
	}
	item, err := s.store.SetLocalStatus(ctx, itemID, expectedRevision, status)
	return item, wrapWorkitemsErr("set local status", err)
}

// ArchiveWorkItem marks a work item as archived with CAS.
func (s *WorkitemsService) ArchiveWorkItem(
	ctx context.Context,
	principal, itemID string,
	expectedRevision uint64,
) (workitems.WorkItem, error) {
	if err := requireWorkitemsLocalPrincipal(principal); err != nil {
		return workitems.WorkItem{}, err
	}
	item, err := s.store.ArchiveWorkItem(ctx, itemID, expectedRevision)
	return item, wrapWorkitemsErr("archive work item", err)
}

// RestoreWorkItem clears archived_at on a work item with CAS.
func (s *WorkitemsService) RestoreWorkItem(
	ctx context.Context,
	principal, itemID string,
	expectedRevision uint64,
) (workitems.WorkItem, error) {
	if err := requireWorkitemsLocalPrincipal(principal); err != nil {
		return workitems.WorkItem{}, err
	}
	item, err := s.store.RestoreWorkItem(ctx, itemID, expectedRevision)
	return item, wrapWorkitemsErr("restore work item", err)
}

func createLocalFingerprint(cmd *CreateLocalWorkItemCommand) string {
	h := sha256.New()
	writeLenPrefixed(h, []byte(cmd.WorkspaceID))
	writeLenPrefixed(h, []byte(cmd.Title))
	writeLenPrefixed(h, []byte(cmd.StatusCategory))
	return hex.EncodeToString(h.Sum(nil))
}
