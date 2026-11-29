package app

import (
	"context"
	"errors"
	"log/slog"
	"slices"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/workitems"
	"github.com/syurodev/fugue/internal/workspace"
)

const (
	workItemPRRefreshTTL      = 60 * time.Second
	workItemPRRefreshMaxItems = 200
	workItemPRQueueCap        = 512
)

// RefreshWorkItemsResult reports which items were scheduled for background PR
// refresh, which were skipped as fresh, and the current gh reader status.
type RefreshWorkItemsResult struct {
	Scheduled     []string
	SkippedFresh  []string
	PRReaderState workitems.PRReaderState
	PRReaderHint  string
}

type workItemPRCacheEntry struct {
	prs       []workitems.PullRequest
	fetchedAt time.Time
}

type workItemsPRRefresher struct {
	store      *workitems.Store
	workspaces *WorkspaceService
	clk        clock.Clock
	reader     *workitems.GHPRReader
	observer   *workItemsObserver

	queue    chan string
	stopCh   chan struct{}
	stopOnce sync.Once
	task     *supervise.Task

	mu          sync.RWMutex
	entries     map[string]workItemPRCacheEntry
	inFlight    map[string]struct{}
	readerState workitems.PRReaderState

	timeouts         atomic.Int64
	malformedOutputs atomic.Int64
	rootErrors       atomic.Int64
	dropped          atomic.Int64
}

func newWorkItemsPRRefresher(
	base context.Context,
	store *workitems.Store,
	workspaces *WorkspaceService,
	clk clock.Clock,
	reader *workitems.GHPRReader,
	observer *workItemsObserver,
) *workItemsPRRefresher {
	if clk == nil {
		clk = clock.Real{}
	}
	initState := workitems.PRReaderStateOK
	if reader == nil || !reader.Available() {
		initState = workitems.PRReaderStateGHMissing
	}
	r := &workItemsPRRefresher{
		store:       store,
		workspaces:  workspaces,
		clk:         clk,
		reader:      reader,
		observer:    observer,
		queue:       make(chan string, workItemPRQueueCap),
		stopCh:      make(chan struct{}),
		entries:     make(map[string]workItemPRCacheEntry),
		inFlight:    make(map[string]struct{}),
		readerState: initState,
	}
	r.task = supervise.Go(base, "workitems.pr_refresher", r.run)
	return r
}

func (r *workItemsPRRefresher) Stop() error {
	if r == nil {
		return nil
	}
	r.stopOnce.Do(func() { close(r.stopCh) })
	if r.task != nil {
		if err := r.task.Wait(); err != nil {
			return errcode.Wrap(errcode.CodeOf(err), "wait workitems pr refresher", err)
		}
	}
	return nil
}

func (r *workItemsPRRefresher) run(ctx context.Context) error {
	for {
		select {
		case <-ctx.Done():
			return nil
		case <-r.stopCh:
			return nil
		case itemID := <-r.queue:
			r.refreshItem(ctx, itemID)
		}
	}
}

func (r *workItemsPRRefresher) Status() workitems.PRReaderStatus {
	if r == nil {
		return workitems.PRReaderStatus{
			State: workitems.PRReaderStateGHMissing,
			Hint:  workitems.PRReaderHint(workitems.PRReaderStateGHMissing),
		}
	}
	r.mu.RLock()
	state := r.readerState
	r.mu.RUnlock()
	return workitems.PRReaderStatus{
		State: state,
		Hint:  workitems.PRReaderHint(state),
	}
}

func (r *workItemsPRRefresher) CachedPRs(itemID string, vaultLocked bool) ([]workitems.PullRequest, workitems.PRReaderStatus) {
	status := r.Status()
	if r == nil || status.State != workitems.PRReaderStateOK {
		return nil, status
	}
	r.mu.RLock()
	entry, ok := r.entries[itemID]
	r.mu.RUnlock()
	if !ok || len(entry.prs) == 0 {
		return nil, status
	}
	out := slices.Clone(entry.prs)
	if vaultLocked {
		for i := range out {
			out[i].Title = ""
		}
	}
	return out, status
}

func (r *workItemsPRRefresher) Schedule(itemIDs []string) (RefreshWorkItemsResult, error) {
	if len(itemIDs) > workItemPRRefreshMaxItems {
		return RefreshWorkItemsResult{}, errcode.New(errcode.InvalidArgument, "at most 200 item_ids may be refreshed at once")
	}
	uniqueIDs, err := deduplicateItemIDs(itemIDs)
	if err != nil {
		return RefreshWorkItemsResult{}, err
	}
	if r == nil || r.reader == nil || !r.reader.Available() {
		return RefreshWorkItemsResult{
			PRReaderState: workitems.PRReaderStateGHMissing,
			PRReaderHint:  workitems.PRReaderHint(workitems.PRReaderStateGHMissing),
		}, nil
	}
	scheduled, skipped, state := r.enqueueFreshlyStale(uniqueIDs)
	return RefreshWorkItemsResult{
		Scheduled:     scheduled,
		SkippedFresh:  skipped,
		PRReaderState: state,
		PRReaderHint:  workitems.PRReaderHint(state),
	}, nil
}

func (r *workItemsPRRefresher) enqueueFreshlyStale(uniqueIDs []string) (scheduled, skipped []string, state workitems.PRReaderState) {
	r.mu.Lock()
	defer r.mu.Unlock()

	now := r.clk.Now().UTC()
	for _, id := range uniqueIDs {
		if r.isFreshOrInFlightLocked(id, now) {
			skipped = append(skipped, id)
			continue
		}
		if r.tryEnqueueLocked(id) {
			scheduled = append(scheduled, id)
		}
	}
	return scheduled, skipped, r.readerState
}

func (r *workItemsPRRefresher) isFreshOrInFlightLocked(id string, now time.Time) bool {
	if _, busy := r.inFlight[id]; busy {
		return true
	}
	entry, ok := r.entries[id]
	return ok && now.Sub(entry.fetchedAt) < workItemPRRefreshTTL
}

func (r *workItemsPRRefresher) tryEnqueueLocked(id string) bool {
	select {
	case <-r.stopCh:
		return false
	default:
	}
	select {
	case r.queue <- id:
		r.inFlight[id] = struct{}{}
		return true
	default:
		r.dropped.Add(1)
		slog.Warn("workitems pr refresh queue full; dropping item",
			"error_code", string(errcode.Unavailable),
			"item_id", id,
			"dropped", r.dropped.Load(),
		)
		return false
	}
}

func deduplicateItemIDs(itemIDs []string) ([]string, error) {
	seen := make(map[string]struct{}, len(itemIDs))
	out := make([]string, 0, len(itemIDs))
	for _, raw := range itemIDs {
		id := strings.TrimSpace(raw)
		if id == "" {
			return nil, errcode.New(errcode.InvalidArgument, "item_id must not be empty")
		}
		if _, ok := seen[id]; ok {
			continue
		}
		seen[id] = struct{}{}
		out = append(out, id)
	}
	return out, nil
}

func (r *workItemsPRRefresher) refreshItem(ctx context.Context, itemID string) {
	defer r.clearInFlight(itemID)

	item, ws, ok := r.loadItemAndWorkspace(ctx, itemID)
	if !ok {
		return
	}
	roots := selectWorkItemRoots(&item, ws)
	if len(roots) == 0 {
		r.storeAndEmit(ctx, itemID, nil)
		return
	}
	authState, authErr := r.reader.AuthStatus(ctx, roots[0].Path)
	if authErr != nil {
		r.recordRootFailure(ctx, itemID, authErr)
		return
	}
	r.setReaderState(authState)
	if authState != workitems.PRReaderStateOK {
		r.storeAndEmit(ctx, itemID, nil)
		return
	}
	prs := r.fetchPRsAcrossRoots(ctx, &item, roots)
	for i := range prs {
		r.observer.ObservePR(ctx, item.WorkspaceID, &prs[i])
	}
	r.storeAndEmit(ctx, itemID, prs)
}

func (r *workItemsPRRefresher) clearInFlight(itemID string) {
	r.mu.Lock()
	delete(r.inFlight, itemID)
	r.mu.Unlock()
}

func (r *workItemsPRRefresher) setReaderState(state workitems.PRReaderState) {
	r.mu.Lock()
	r.readerState = state
	r.mu.Unlock()
}

func (r *workItemsPRRefresher) storeAndEmit(ctx context.Context, itemID string, prs []workitems.PullRequest) {
	r.mu.Lock()
	r.entries[itemID] = workItemPRCacheEntry{
		prs:       slices.Clone(prs),
		fetchedAt: r.clk.Now().UTC(),
	}
	r.mu.Unlock()

	if err := r.store.RecordPRUpdated(ctx, itemID); err != nil {
		slog.WarnContext(ctx, "workitems pr update event failed",
			"error_code", string(errcode.CodeOf(err)),
			"item_id", itemID,
		)
	}
}

func (r *workItemsPRRefresher) loadItemAndWorkspace(
	ctx context.Context,
	itemID string,
) (workitems.WorkItem, *workspace.Workspace, bool) {
	item, err := r.store.GetWorkItem(ctx, itemID)
	if err != nil {
		r.rootErrors.Add(1)
		slog.WarnContext(ctx, "workitems pr refresh failed loading item",
			"error_code", string(errcode.CodeOf(err)),
			"item_id", itemID,
			"errors", r.rootErrors.Load(),
		)
		return workitems.WorkItem{}, nil, false
	}
	ws, err := r.workspaces.domain.GetWorkspace(ctx, item.WorkspaceID)
	if err != nil {
		r.rootErrors.Add(1)
		slog.WarnContext(ctx, "workitems pr refresh failed loading workspace",
			"error_code", string(errcode.CodeOf(err)),
			"item_id", itemID,
			"errors", r.rootErrors.Load(),
		)
		return workitems.WorkItem{}, nil, false
	}
	return item, ws, true
}

func (r *workItemsPRRefresher) fetchPRsAcrossRoots(
	ctx context.Context,
	item *workitems.WorkItem,
	roots []workspace.Root,
) []workitems.PullRequest {
	byKey := make(map[prDedupKey]workitems.PullRequest)
	itemKey := item.Key()
	for _, root := range roots {
		found, err := r.fetchRootPRs(ctx, item, root, itemKey)
		if err != nil {
			if !errors.Is(err, workitems.ErrGHNotGitHubRepo) {
				r.recordRootFailure(ctx, item.ItemID, err)
			}
			continue
		}
		mergePRMap(byKey, found)
	}
	return sortPRs(byKey)
}

func (r *workItemsPRRefresher) fetchRootPRs(
	ctx context.Context,
	item *workitems.WorkItem,
	root workspace.Root,
	itemKey string,
) ([]workitems.PullRequest, error) {
	var collected []workitems.PullRequest
	for _, branch := range collectRootBranches(item, root, itemKey) {
		prs, err := r.reader.ListPRsByBranch(ctx, root.Path, branch)
		if err != nil {
			return nil, errcode.Wrap(errcode.CodeOf(err), "list prs by branch", err)
		}
		collected = append(collected, prs...)
	}
	if itemKey != "" {
		prs, err := r.reader.ListPRsByKey(ctx, root.Path, itemKey)
		if err != nil {
			return nil, errcode.Wrap(errcode.CodeOf(err), "list prs by key", err)
		}
		collected = append(collected, prs...)
	}
	return collected, nil
}

func (r *workItemsPRRefresher) recordRootFailure(ctx context.Context, itemID string, err error) {
	code := errcode.CodeOf(err)
	switch {
	case code == errcode.DeadlineExceeded:
		n := r.timeouts.Add(1)
		slog.WarnContext(ctx, "workitems gh root timed out",
			"error_code", string(code),
			"item_id", itemID,
			"timeouts", n,
		)
	case strings.Contains(err.Error(), "malformed"):
		n := r.malformedOutputs.Add(1)
		slog.WarnContext(ctx, "workitems gh root returned malformed JSON",
			"error_code", string(code),
			"item_id", itemID,
			"malformed", n,
		)
	default:
		n := r.rootErrors.Add(1)
		slog.WarnContext(ctx, "workitems gh root failed",
			"error_code", string(code),
			"item_id", itemID,
			"errors", n,
		)
	}
}

func selectWorkItemRoots(item *workitems.WorkItem, ws *workspace.Workspace) []workspace.Root {
	if ws == nil || len(ws.Roots) == 0 {
		return nil
	}
	if len(item.Roots) == 0 {
		return slices.Clone(ws.Roots)
	}
	byName := make(map[string]workspace.Root, len(ws.Roots))
	for _, r := range ws.Roots {
		byName[r.Name] = r
	}
	out := make([]workspace.Root, 0, len(item.Roots))
	for _, name := range item.Roots {
		if r, ok := byName[name]; ok {
			out = append(out, r)
		}
	}
	return out
}

func collectRootBranches(item *workitems.WorkItem, root workspace.Root, itemKey string) []string {
	seen := make(map[string]struct{})
	var out []string
	prefix := root.Name + ":"
	for i := range item.Links {
		lnk := &item.Links[i]
		if lnk.TargetKind != workitems.TargetBranch || lnk.State != workitems.LinkStateLinked {
			continue
		}
		if branch, ok := strings.CutPrefix(lnk.TargetRef, prefix); ok && branch != "" {
			if _, dup := seen[branch]; !dup {
				seen[branch] = struct{}{}
				out = append(out, branch)
			}
		}
	}
	if cur, ok := workitems.ReadGitBranch(root.Path); ok && branchMatchesKey(cur, itemKey) {
		if _, dup := seen[cur]; !dup {
			out = append(out, cur)
		}
	}
	return out
}

func branchMatchesKey(branch, itemKey string) bool {
	if branch == "" || itemKey == "" {
		return false
	}
	proj := workitems.ProjectFromKey(itemKey)
	if proj == "" {
		return false
	}
	for _, m := range workitems.DetectKeys(branch, workitems.NewKnownProjects(proj), nil) {
		if m.Key == itemKey {
			return true
		}
	}
	return false
}

type prDedupKey struct {
	repo   string
	number int
}

func mergePRMap(dst map[prDedupKey]workitems.PullRequest, src []workitems.PullRequest) {
	for i := range src {
		pr := src[i]
		k := prDedupKey{repo: pr.Repo, number: pr.Number}
		if prev, exists := dst[k]; !exists || pr.UpdatedAt.After(prev.UpdatedAt) {
			dst[k] = pr
		}
	}
}

func sortPRs(m map[prDedupKey]workitems.PullRequest) []workitems.PullRequest {
	if len(m) == 0 {
		return nil
	}
	out := make([]workitems.PullRequest, 0, len(m))
	for k := range m {
		out = append(out, m[k])
	}
	sort.Slice(out, func(i, j int) bool {
		if !out[i].UpdatedAt.Equal(out[j].UpdatedAt) {
			return out[i].UpdatedAt.After(out[j].UpdatedAt)
		}
		if out[i].Repo != out[j].Repo {
			return out[i].Repo < out[j].Repo
		}
		return out[i].Number < out[j].Number
	})
	return out
}
