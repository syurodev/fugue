package app

import (
	"context"
	"errors"
	"log/slog"
	"path/filepath"
	"slices"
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
	workItemPRRefreshTTL        = 60 * time.Second
	workItemPRAuthTTL           = 5 * time.Minute
	workItemPRBranchFallbackTTL = 10 * time.Minute
	workItemPRRefreshMaxItems   = 200
	workItemPRQueueCap          = 64
)

// RefreshWorkItemsResult reports which items were scheduled for background PR
// refresh, which were skipped as fresh, and the current gh reader status.
type RefreshWorkItemsResult struct {
	Scheduled     []string
	SkippedFresh  []string
	PRReaderState workitems.PRReaderState
	PRReaderHint  string
}

type prObservedSig struct {
	headRefName string
	title       string
}

type workItemPRCacheEntry struct {
	prs         []workitems.PullRequest
	byRoot      map[string][]workitems.PullRequest
	readerState workitems.PRReaderState
	fetchedAt   time.Time
}

type workItemPRRootCacheEntry struct {
	prs       []workitems.PullRequest
	observed  map[prDedupKey]prObservedSig
	nonGitHub bool
	fetchedAt time.Time
}

type branchFallbackKey struct {
	cleanRoot string
	branch    string
}

type branchFallbackCacheEntry struct {
	prs       []workitems.PullRequest
	fetchedAt time.Time
}

type workItemsPRRefresher struct {
	store      *workitems.Store
	workspaces *WorkspaceService
	clk        clock.Clock
	reader     *workitems.GHPRReader
	observer   *workItemsObserver

	queue    chan []string
	stopCh   chan struct{}
	stopOnce sync.Once
	task     *supervise.Task

	mu            sync.RWMutex
	entries       map[string]workItemPRCacheEntry
	rootCache     map[string]workItemPRRootCacheEntry
	branchCache   map[branchFallbackKey]branchFallbackCacheEntry
	inFlight      map[string]struct{}
	readerState   workitems.PRReaderState
	authCheckedAt time.Time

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
		queue:       make(chan []string, workItemPRQueueCap),
		stopCh:      make(chan struct{}),
		entries:     make(map[string]workItemPRCacheEntry),
		rootCache:   make(map[string]workItemPRRootCacheEntry),
		branchCache: make(map[branchFallbackKey]branchFallbackCacheEntry),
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
		case batch := <-r.queue:
			r.refreshBatch(ctx, batch)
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
	scheduled, skipped, state := r.enqueueBatch(uniqueIDs)
	return RefreshWorkItemsResult{
		Scheduled:     scheduled,
		SkippedFresh:  skipped,
		PRReaderState: state,
		PRReaderHint:  workitems.PRReaderHint(state),
	}, nil
}

func (r *workItemsPRRefresher) enqueueBatch(uniqueIDs []string) (scheduled, skipped []string, state workitems.PRReaderState) {
	r.mu.Lock()
	defer r.mu.Unlock()

	now := r.clk.Now().UTC()
	var toQueue []string
	for _, id := range uniqueIDs {
		if r.isFreshOrInFlightLocked(id, now) {
			skipped = append(skipped, id)
			continue
		}
		toQueue = append(toQueue, id)
	}
	if len(toQueue) > 0 && r.tryEnqueueBatchLocked(toQueue) {
		scheduled = toQueue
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

func (r *workItemsPRRefresher) tryEnqueueBatchLocked(batch []string) bool {
	select {
	case <-r.stopCh:
		return false
	default:
	}
	select {
	case r.queue <- batch:
		for _, id := range batch {
			r.inFlight[id] = struct{}{}
		}
		return true
	default:
		r.dropped.Add(int64(len(batch)))
		slog.Warn("workitems pr refresh queue full; dropping batch",
			"error_code", string(errcode.Unavailable),
			"count", len(batch),
			"dropped", r.dropped.Load(),
		)
		return false
	}
}

func (r *workItemsPRRefresher) refreshBatch(ctx context.Context, itemIDs []string) {
	defer r.clearInFlightBatch(itemIDs)

	loaded := r.loadBatchItems(ctx, itemIDs)
	if len(loaded) == 0 {
		return
	}
	authCwd, hasRoots := firstBatchRootPath(loaded)
	if !hasRoots {
		r.stampAndEmitBatch(ctx, loaded, nil, r.Status().State)
		return
	}
	authState, authErr := r.ensureAuthState(ctx, authCwd)
	if authErr != nil {
		r.recordRootFailure(ctx, "", authErr)
		r.stampBatchFailureThrottle(loaded)
		return
	}
	if authState != workitems.PRReaderStateOK {
		r.stampAndEmitBatch(ctx, loaded, nil, authState)
		return
	}

	rootResults := r.fetchUniqueRoots(ctx, loaded)
	for i := range loaded {
		prs, byRoot := r.matchItemPRs(ctx, &loaded[i], rootResults)
		r.storeItemAndEmit(ctx, loaded[i].item.ItemID, prs, byRoot, authState)
	}
}

func (r *workItemsPRRefresher) ensureAuthState(ctx context.Context, cwd string) (workitems.PRReaderState, error) {
	now := r.clk.Now().UTC()
	r.mu.RLock()
	if !r.authCheckedAt.IsZero() && now.Sub(r.authCheckedAt) < workItemPRAuthTTL {
		state := r.readerState
		r.mu.RUnlock()
		return state, nil
	}
	r.mu.RUnlock()

	authState, authErr := r.reader.AuthStatus(ctx, cwd)
	if authErr != nil {
		return workitems.PRReaderStateOK, errcode.Wrap(errcode.CodeOf(authErr), "check gh auth status", authErr)
	}
	r.mu.Lock()
	r.readerState = authState
	r.authCheckedAt = r.clk.Now().UTC()
	r.mu.Unlock()
	return authState, nil
}

func (r *workItemsPRRefresher) fetchUniqueRoots(ctx context.Context, loaded []batchWorkItem) map[string]rootFetchResult {
	groups := collectUniqueRoots(loaded)
	results := make(map[string]rootFetchResult, len(groups))
	for cleanPath, group := range groups {
		results[cleanPath] = r.fetchOrReuseRoot(ctx, group)
	}
	return results
}

func (r *workItemsPRRefresher) fetchOrReuseRoot(ctx context.Context, group *uniqueRootGroup) rootFetchResult {
	now := r.clk.Now().UTC()
	r.mu.RLock()
	cached, ok := r.rootCache[group.cleanPath]
	r.mu.RUnlock()
	if ok && now.Sub(cached.fetchedAt) < workItemPRRefreshTTL {
		return rootFetchResult{prs: cached.prs, nonGitHub: cached.nonGitHub}
	}

	prs, err := r.reader.ListRootPRs(ctx, group.rawPath)
	if err != nil {
		if errors.Is(err, workitems.ErrGHNotGitHubRepo) {
			r.mu.Lock()
			r.rootCache[group.cleanPath] = workItemPRRootCacheEntry{nonGitHub: true, fetchedAt: r.clk.Now().UTC()}
			r.mu.Unlock()
			return rootFetchResult{nonGitHub: true}
		}
		r.recordRootFailure(ctx, "", err)
		return rootFetchResult{failed: true}
	}

	changed, nextObs := diffAndBuildObserved(cached.observed, prs)
	r.mu.Lock()
	r.rootCache[group.cleanPath] = workItemPRRootCacheEntry{
		prs:       slices.Clone(prs),
		observed:  nextObs,
		fetchedAt: r.clk.Now().UTC(),
	}
	r.mu.Unlock()

	for _, wsID := range group.workspaceIDs {
		for i := range changed {
			r.observer.ObservePR(ctx, wsID, &changed[i])
		}
	}
	return rootFetchResult{prs: prs}
}

func (r *workItemsPRRefresher) matchItemPRs(
	ctx context.Context,
	bw *batchWorkItem,
	rootResults map[string]rootFetchResult,
) ([]workitems.PullRequest, map[string][]workitems.PullRequest) {
	byKey := make(map[prDedupKey]workitems.PullRequest)
	prevByRoot := r.prevItemPRsByRoot(bw.item.ItemID)
	nextByRoot := make(map[string][]workitems.PullRequest, len(bw.roots))
	itemKey := bw.item.Key()

	for _, root := range bw.roots {
		cleanPath := filepath.Clean(root.Path)
		res := rootResults[cleanPath]
		if res.nonGitHub {
			continue
		}
		if res.failed {
			if prev, ok := prevByRoot[cleanPath]; ok {
				nextByRoot[cleanPath] = slices.Clone(prev)
				mergeAllPRs(byKey, prev)
			}
			continue
		}
		matched := r.matchSingleRootPRs(ctx, bw, root, cleanPath, itemKey, res.prs)
		nextByRoot[cleanPath] = matched
		mergeAllPRs(byKey, matched)
	}
	return sortPRs(byKey), nextByRoot
}

func (r *workItemsPRRefresher) matchSingleRootPRs(
	ctx context.Context,
	bw *batchWorkItem,
	root workspace.Root,
	cleanPath, itemKey string,
	rootPRs []workitems.PullRequest,
) []workitems.PullRequest {
	rootMap := make(map[prDedupKey]workitems.PullRequest)
	linked := collectLinkedRootBranches(&bw.item, root)
	curBranch, hasCur := matchingCurrentBranch(root.Path, itemKey)
	seenHeads := make(map[string]struct{}, len(rootPRs))

	for i := range rootPRs {
		pr := &rootPRs[i]
		if pr.HeadRefName != "" {
			seenHeads[pr.HeadRefName] = struct{}{}
		}
		if prMatchesItem(pr, itemKey, bw.known, bw.sites, linked, curBranch, hasCur) {
			mergeOnePR(rootMap, pr)
		}
	}
	r.fetchMissingLinkedBranches(ctx, bw, root, cleanPath, linked, seenHeads, rootMap)
	return sortPRs(rootMap)
}

func (r *workItemsPRRefresher) fetchMissingLinkedBranches(
	ctx context.Context,
	bw *batchWorkItem,
	root workspace.Root,
	cleanPath string,
	linked []string,
	seenHeads map[string]struct{},
	byKey map[prDedupKey]workitems.PullRequest,
) {
	for _, branch := range linked {
		if _, found := seenHeads[branch]; found {
			continue
		}
		prs, ok := r.fetchOrReuseBranchFallback(ctx, bw.item.ItemID, bw.item.WorkspaceID, root.Path, cleanPath, branch)
		if !ok {
			continue
		}
		mergeAllPRs(byKey, prs)
	}
}

func (r *workItemsPRRefresher) fetchOrReuseBranchFallback(
	ctx context.Context,
	itemID, workspaceID, rawRootPath, cleanPath, branch string,
) ([]workitems.PullRequest, bool) {
	key := branchFallbackKey{cleanRoot: cleanPath, branch: branch}
	now := r.clk.Now().UTC()
	r.mu.RLock()
	cached, ok := r.branchCache[key]
	r.mu.RUnlock()
	if ok && now.Sub(cached.fetchedAt) < workItemPRBranchFallbackTTL {
		return cached.prs, true
	}

	prs, err := r.reader.ListPRsByBranch(ctx, rawRootPath, branch)
	if err != nil {
		if !errors.Is(err, workitems.ErrGHNotGitHubRepo) {
			r.recordRootFailure(ctx, itemID, err)
		}
		return nil, false
	}

	changed := r.recordBranchFallbackCache(key, cleanPath, prs)
	for i := range changed {
		r.observer.ObservePR(ctx, workspaceID, &changed[i])
	}
	return prs, true
}

func (r *workItemsPRRefresher) recordBranchFallbackCache(
	key branchFallbackKey,
	cleanPath string,
	prs []workitems.PullRequest,
) []workitems.PullRequest {
	r.mu.Lock()
	defer r.mu.Unlock()

	r.branchCache[key] = branchFallbackCacheEntry{
		prs:       slices.Clone(prs),
		fetchedAt: r.clk.Now().UTC(),
	}
	rootEntry := r.rootCache[cleanPath]
	if rootEntry.observed == nil {
		rootEntry.observed = make(map[prDedupKey]prObservedSig, len(prs))
	}
	var changed []workitems.PullRequest
	for i := range prs {
		pr := &prs[i]
		k := prDedupKey{repo: pr.Repo, number: pr.Number}
		sig := prObservedSig{headRefName: pr.HeadRefName, title: pr.Title}
		if prev, exists := rootEntry.observed[k]; !exists || prev != sig {
			changed = append(changed, *pr)
		}
		rootEntry.observed[k] = sig
	}
	r.rootCache[cleanPath] = rootEntry
	return changed
}
