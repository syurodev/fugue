package app

import (
	"context"
	"errors"
	"log/slog"
	"path/filepath"
	"slices"
	"sort"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/workitems"
	"github.com/syurodev/fugue/internal/workspace"
)

type batchWorkItem struct {
	item  workitems.WorkItem
	roots []workspace.Root
	known *workitems.KnownProjects
	sites []string
}

type uniqueRootGroup struct {
	cleanPath    string
	rawPath      string
	workspaceIDs []string
}

type rootFetchResult struct {
	prs       []workitems.PullRequest
	nonGitHub bool
	failed    bool
}

type prDedupKey struct {
	repo   string
	number int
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

func (r *workItemsPRRefresher) loadBatchItems(ctx context.Context, itemIDs []string) []batchWorkItem {
	out := make([]batchWorkItem, 0, len(itemIDs))
	wsCache := make(map[string]*workspace.Workspace)
	effCache := make(map[string]workspace.EffectiveConfig)
	knownCache := make(map[string]*workitems.KnownProjects)

	for _, id := range itemIDs {
		item, err := r.store.GetWorkItem(ctx, id)
		if err != nil {
			r.logLoadErr(ctx, "workitems pr refresh failed loading item", id, err)
			continue
		}
		ws, eff, known, ok := r.loadWorkspaceAndKnown(ctx, item.WorkspaceID, wsCache, effCache, knownCache)
		if !ok {
			continue
		}
		out = append(out, batchWorkItem{
			item:  item,
			roots: selectWorkItemRoots(&item, ws),
			known: known,
			sites: eff.Workitems.Jira.Sites,
		})
	}
	return out
}

func (r *workItemsPRRefresher) loadWorkspaceAndKnown(
	ctx context.Context,
	workspaceID string,
	wsCache map[string]*workspace.Workspace,
	effCache map[string]workspace.EffectiveConfig,
	knownCache map[string]*workitems.KnownProjects,
) (*workspace.Workspace, workspace.EffectiveConfig, *workitems.KnownProjects, bool) {
	if ws, ok := wsCache[workspaceID]; ok {
		return ws, effCache[workspaceID], knownCache[workspaceID], true
	}
	eff, ws, err := r.workspaces.domain.GetEffectiveConfig(ctx, workspaceID, nil)
	if err != nil {
		r.logLoadErr(ctx, "workitems pr refresh failed loading workspace", workspaceID, err)
		return nil, workspace.EffectiveConfig{}, nil, false
	}
	known, err := r.observer.buildKnownProjects(ctx, workspaceID, ws.Name, &eff)
	if err != nil {
		r.logLoadErr(ctx, "workitems pr refresh failed loading known projects", workspaceID, err)
		return nil, workspace.EffectiveConfig{}, nil, false
	}
	wsCache[workspaceID] = ws
	effCache[workspaceID] = eff
	knownCache[workspaceID] = known
	return ws, eff, known, true
}

func (r *workItemsPRRefresher) logLoadErr(ctx context.Context, msg, id string, err error) {
	n := r.rootErrors.Add(1)
	slog.WarnContext(ctx, msg,
		"error_code", string(errcode.CodeOf(err)),
		"id", id,
		"errors", n,
	)
}

func firstBatchRootPath(loaded []batchWorkItem) (string, bool) {
	for i := range loaded {
		if len(loaded[i].roots) > 0 {
			return loaded[i].roots[0].Path, true
		}
	}
	return "", false
}

func collectUniqueRoots(loaded []batchWorkItem) map[string]*uniqueRootGroup {
	groups := make(map[string]*uniqueRootGroup)
	wsSeen := make(map[string]map[string]struct{})
	for i := range loaded {
		wsID := loaded[i].item.WorkspaceID
		for _, root := range loaded[i].roots {
			clean := filepath.Clean(root.Path)
			g, ok := groups[clean]
			if !ok {
				g = &uniqueRootGroup{cleanPath: clean, rawPath: root.Path}
				groups[clean] = g
				wsSeen[clean] = make(map[string]struct{})
			}
			if _, dup := wsSeen[clean][wsID]; !dup {
				wsSeen[clean][wsID] = struct{}{}
				g.workspaceIDs = append(g.workspaceIDs, wsID)
			}
		}
	}
	return groups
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

func collectLinkedRootBranches(item *workitems.WorkItem, root workspace.Root) []string {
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
	return out
}

func matchingCurrentBranch(rootPath, itemKey string) (string, bool) {
	cur, ok := workitems.ReadGitBranch(rootPath)
	if !ok || !branchMatchesKey(cur, itemKey) {
		return "", false
	}
	return cur, true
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

func prMatchesItem(
	pr *workitems.PullRequest,
	itemKey string,
	known *workitems.KnownProjects,
	sites []string,
	linkedBranches []string,
	curBranch string,
	hasCur bool,
) bool {
	if hasCur && pr.HeadRefName == curBranch {
		return true
	}
	if slices.Contains(linkedBranches, pr.HeadRefName) {
		return true
	}
	if itemKey == "" {
		return false
	}
	for _, m := range workitems.DetectKeys(pr.HeadRefName, known, nil) {
		if m.Key == itemKey {
			return true
		}
	}
	for _, m := range workitems.DetectKeys(pr.Title, known, sites) {
		if m.Key == itemKey {
			return true
		}
	}
	return false
}

func mergeOnePR(dst map[prDedupKey]workitems.PullRequest, pr *workitems.PullRequest) {
	k := prDedupKey{repo: pr.Repo, number: pr.Number}
	if prev, exists := dst[k]; !exists || pr.UpdatedAt.After(prev.UpdatedAt) {
		dst[k] = *pr
	}
}

func mergeAllPRs(dst map[prDedupKey]workitems.PullRequest, src []workitems.PullRequest) {
	for i := range src {
		mergeOnePR(dst, &src[i])
	}
}

func diffAndBuildObserved(
	prev map[prDedupKey]prObservedSig,
	prs []workitems.PullRequest,
) ([]workitems.PullRequest, map[prDedupKey]prObservedSig) {
	next := make(map[prDedupKey]prObservedSig, len(prs))
	var changed []workitems.PullRequest
	for i := range prs {
		pr := &prs[i]
		k := prDedupKey{repo: pr.Repo, number: pr.Number}
		sig := prObservedSig{headRefName: pr.HeadRefName, title: pr.Title}
		next[k] = sig
		if oldSig, existed := prev[k]; !existed || oldSig != sig {
			changed = append(changed, *pr)
		}
	}
	return changed, next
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

func (r *workItemsPRRefresher) clearInFlightBatch(itemIDs []string) {
	r.mu.Lock()
	for _, id := range itemIDs {
		delete(r.inFlight, id)
	}
	r.mu.Unlock()
}

func (r *workItemsPRRefresher) prevItemPRsByRoot(itemID string) map[string][]workitems.PullRequest {
	r.mu.RLock()
	prev := r.entries[itemID].byRoot
	r.mu.RUnlock()
	return prev
}

func (r *workItemsPRRefresher) stampBatchFailureThrottle(loaded []batchWorkItem) {
	now := r.clk.Now().UTC()
	r.mu.Lock()
	for i := range loaded {
		id := loaded[i].item.ItemID
		prev := r.entries[id]
		r.entries[id] = workItemPRCacheEntry{
			prs:         prev.prs,
			byRoot:      prev.byRoot,
			readerState: prev.readerState,
			fetchedAt:   now,
		}
	}
	r.mu.Unlock()
}

func (r *workItemsPRRefresher) stampAndEmitBatch(
	ctx context.Context,
	loaded []batchWorkItem,
	prs []workitems.PullRequest,
	readerState workitems.PRReaderState,
) {
	for i := range loaded {
		r.storeItemAndEmit(ctx, loaded[i].item.ItemID, prs, nil, readerState)
	}
}

func (r *workItemsPRRefresher) storeItemAndEmit(
	ctx context.Context,
	itemID string,
	prs []workitems.PullRequest,
	byRoot map[string][]workitems.PullRequest,
	readerState workitems.PRReaderState,
) {
	r.mu.Lock()
	prev, hadPrev := r.entries[itemID]
	changed := prViewChanged(hadPrev, &prev, prs, readerState)
	r.entries[itemID] = workItemPRCacheEntry{
		prs:         slices.Clone(prs),
		byRoot:      byRoot,
		readerState: readerState,
		fetchedAt:   r.clk.Now().UTC(),
	}
	r.mu.Unlock()

	if !changed {
		return
	}
	if err := r.store.RecordPRUpdated(ctx, itemID); err != nil {
		slog.WarnContext(ctx, "workitems pr update event failed",
			"error_code", string(errcode.CodeOf(err)),
			"item_id", itemID,
		)
	}
}

func prViewChanged(
	hadPrev bool,
	prev *workItemPRCacheEntry,
	nextPRs []workitems.PullRequest,
	nextReaderState workitems.PRReaderState,
) bool {
	if !hadPrev {
		return nextReaderState != workitems.PRReaderStateOK || len(nextPRs) > 0
	}
	if prev.readerState != nextReaderState || len(prev.prs) != len(nextPRs) {
		return true
	}
	prevByKey := make(map[prDedupKey]workitems.PullRequest, len(prev.prs))
	for i := range prev.prs {
		pr := prev.prs[i]
		prevByKey[prDedupKey{repo: pr.Repo, number: pr.Number}] = pr
	}
	for i := range nextPRs {
		cur := &nextPRs[i]
		old, ok := prevByKey[prDedupKey{repo: cur.Repo, number: cur.Number}]
		if !ok || !prAPIViewEqual(&old, cur) {
			return true
		}
	}
	return false
}

func prAPIViewEqual(a, b *workitems.PullRequest) bool {
	return a.Repo == b.Repo &&
		a.Number == b.Number &&
		a.URL == b.URL &&
		a.Title == b.Title &&
		a.State == b.State &&
		a.Draft == b.Draft &&
		a.ReviewDecision == b.ReviewDecision &&
		a.CombinedCI == b.CombinedCI &&
		a.UpdatedAt.Equal(b.UpdatedAt)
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
	case errors.Is(err, workitems.ErrGHMalformedOutput):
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
