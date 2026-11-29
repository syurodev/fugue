package app

import (
	"context"
	"encoding/json"
	"log/slog"
	"path"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workitems"
	"github.com/syurodev/fugue/internal/workspace"
)

const workItemObserverQueueCap = 256

// WorkItemObserver receives committed transcript items for best-effort
// work-item soft linking and snapshot extraction (task-hub §5, §6.1).
type WorkItemObserver interface {
	ObserveTranscriptItem(sessionID string, item *transcript.Item)
}

type workItemObservation struct {
	sessionID string
	item      *transcript.Item
}

type workItemsObserver struct {
	store       *workitems.Store
	workspaces  *WorkspaceService
	vendorStore *vendorstore.Store
	vault       *vault.Service

	queue    chan workItemObservation
	stopCh   chan struct{}
	stopOnce sync.Once
	task     *supervise.Task

	dropped            atomic.Int64
	malformedSnapshots atomic.Int64
	errors             atomic.Int64
}

func newWorkItemsObserver(
	base context.Context,
	store *workitems.Store,
	workspaces *WorkspaceService,
	vs *vendorstore.Store,
	v *vault.Service,
) *workItemsObserver {
	obs := &workItemsObserver{
		store:       store,
		workspaces:  workspaces,
		vendorStore: vs,
		vault:       v,
		queue:       make(chan workItemObservation, workItemObserverQueueCap),
		stopCh:      make(chan struct{}),
	}
	obs.task = supervise.Go(base, "workitems.observer", obs.run)
	return obs
}

func (o *workItemsObserver) Stop() error {
	if o == nil {
		return nil
	}
	o.stopOnce.Do(func() { close(o.stopCh) })
	if o.task != nil {
		if err := o.task.Wait(); err != nil {
			return errcode.Wrap(errcode.CodeOf(err), "wait workitems observer", err)
		}
	}
	return nil
}

func (o *workItemsObserver) ObserveTranscriptItem(sessionID string, item *transcript.Item) {
	if o == nil || item == nil || sessionID == "" {
		return
	}
	if o.vault == nil || o.vault.Snapshot().State != vault.StateUnlocked {
		return
	}
	select {
	case <-o.stopCh:
		return
	default:
	}
	select {
	case o.queue <- workItemObservation{sessionID: sessionID, item: item}:
	default:
		o.dropped.Add(1)
		slog.Warn("workitems observer queue full; dropping observation",
			"error_code", string(errcode.Unavailable),
			"session_id", sessionID,
		)
	}
}

func (o *workItemsObserver) run(ctx context.Context) error {
	for {
		select {
		case <-ctx.Done():
			return nil
		case <-o.stopCh:
			for {
				select {
				case ev := <-o.queue:
					o.processObservation(ctx, ev)
				default:
					return nil
				}
			}
		case ev := <-o.queue:
			o.processObservation(ctx, ev)
		}
	}
}

func (o *workItemsObserver) processObservation(ctx context.Context, ev workItemObservation) {
	if o.vault == nil || o.vault.Snapshot().State != vault.StateUnlocked {
		return
	}
	sess, _, _, err := o.vendorStore.Overview(ctx, ev.sessionID)
	if err != nil {
		o.recordError(ctx, ev.sessionID, err)
		return
	}
	eff, ws, err := o.workspaces.domain.GetEffectiveConfig(ctx, sess.WorkspaceID, nil)
	if err != nil {
		o.recordError(ctx, ev.sessionID, err)
		return
	}
	known, err := o.buildKnownProjects(ctx, sess.WorkspaceID, ws.Name, &eff)
	if err != nil {
		o.recordError(ctx, ev.sessionID, err)
		return
	}

	// ObservePR (FUG-78): PR title and head branch linking (source=pr) hooks here.
	o.dispatchObservation(ctx, &sess, ws, &eff, known, ev.item)
}

func (o *workItemsObserver) dispatchObservation(
	ctx context.Context,
	sess *vendorstore.Session,
	ws *workspace.Workspace,
	eff *workspace.EffectiveConfig,
	known *workitems.KnownProjects,
	item *transcript.Item,
) {
	if item.Kind == transcript.UserMessage {
		o.handleUserMessage(ctx, sess, ws, eff, known, item)
		return
	}
	if item.Kind == transcript.ToolCall {
		o.handleToolCall(ctx, sess, eff, known, item)
		return
	}
	if item.Kind == transcript.AssistantMessage {
		if msg, ok := item.Content.(transcript.AssistantMessageContent); ok {
			o.handleSuggestedText(ctx, sess.WorkspaceID, sess.ID, eff, known, msg.Text)
		}
		return
	}
	if item.Kind == transcript.Command {
		if cmd, ok := item.Content.(transcript.CommandContent); ok {
			text := cmd.Name + " " + strings.Join(cmd.Args, " ")
			o.handleSuggestedText(ctx, sess.WorkspaceID, sess.ID, eff, known, text)
		}
	}
}

func (o *workItemsObserver) buildKnownProjects(
	ctx context.Context,
	workspaceID, workspaceName string,
	eff *workspace.EffectiveConfig,
) (*workitems.KnownProjects, error) {
	known, err := o.store.KnownProjects(ctx, eff.Workitems.Jira.Projects)
	if err != nil {
		return nil, wrapWorkitemsErr("load known projects", err)
	}
	if b, bErr := o.store.GetBoard(ctx, workspaceID); bErr == nil && b.KeyPrefix != "" {
		known.Add(b.KeyPrefix)
	} else if eff.Tasks.KeyPrefix != "" {
		known.Add(eff.Tasks.KeyPrefix)
	} else {
		known.Add(workitems.DefaultKeyPrefix(workspaceName))
	}
	return known, nil
}

func (o *workItemsObserver) handleUserMessage(
	ctx context.Context,
	sess *vendorstore.Session,
	ws *workspace.Workspace,
	eff *workspace.EffectiveConfig,
	known *workitems.KnownProjects,
	item *transcript.Item,
) {
	msg, ok := item.Content.(transcript.UserMessageContent)
	if ok {
		matches := workitems.DetectKeys(msg.Text, known, eff.Workitems.Jira.Sites)
		for _, m := range matches {
			o.linkMatch(ctx, sess.WorkspaceID, sess.ID, eff, m, workitems.LinkSourcePrompt, workitems.LinkStateLinked, true)
		}
	}
	o.observeSessionBranch(ctx, sess, ws, eff, known)
}

func (o *workItemsObserver) observeSessionBranch(
	ctx context.Context,
	sess *vendorstore.Session,
	ws *workspace.Workspace,
	eff *workspace.EffectiveConfig,
	known *workitems.KnownProjects,
) {
	root, ok := selectSessionRoot(ws, sess.WorkspaceRoot)
	if !ok {
		return
	}
	branch, ok := workitems.ReadGitBranch(root.Path)
	if !ok {
		return
	}
	matches := workitems.DetectKeys(branch, known, nil)
	branchRef := root.Name + ":" + branch
	for _, m := range matches {
		itemID, resolved := o.resolveMatch(ctx, sess.WorkspaceID, eff, m, true)
		if !resolved {
			continue
		}
		o.applyLink(ctx, sess.ID, itemID, workitems.TargetBranch, branchRef, workitems.LinkSourceBranch, workitems.LinkStateLinked)
		o.applyLink(ctx, sess.ID, itemID, workitems.TargetSession, sess.ID, workitems.LinkSourceBranch, workitems.LinkStateLinked)
	}
}

func selectSessionRoot(ws *workspace.Workspace, rootName string) (workspace.Root, bool) {
	if ws == nil || len(ws.Roots) == 0 {
		return workspace.Root{}, false
	}
	for _, r := range ws.Roots {
		if r.Name == rootName {
			return r, true
		}
	}
	return ws.Roots[0], true
}

func (o *workItemsObserver) handleToolCall(
	ctx context.Context,
	sess *vendorstore.Session,
	eff *workspace.EffectiveConfig,
	known *workitems.KnownProjects,
	item *transcript.Item,
) {
	tc, ok := item.Content.(transcript.ToolCallContent)
	if !ok {
		return
	}
	meta, hasMeta := item.Metadata.(transcript.ToolCallMetadata)
	if !hasMeta {
		return
	}
	rule, matched := matchMCPTool(eff.Workitems.Jira.MCPTools, meta.ToolName)
	if !matched {
		o.handleSuggestedText(ctx, sess.WorkspaceID, sess.ID, eff, known, tc.Output)
		return
	}
	if keyVal := extractJSONStringField(tc.Input, rule.KeyInput); keyVal != "" {
		o.linkMCPReadKey(ctx, sess.WorkspaceID, sess.ID, eff, keyVal)
	}
	if strings.TrimSpace(tc.Output) != "" {
		fetchedAt := item.UpdatedAt
		if fetchedAt.IsZero() {
			fetchedAt = item.CreatedAt
		}
		o.extractAndUpsertSnapshot(ctx, sess.WorkspaceID, sess.ID, eff, tc.Output, fetchedAt)
	}
}

func (o *workItemsObserver) linkMCPReadKey(
	ctx context.Context,
	workspaceID, sessionID string,
	eff *workspace.EffectiveConfig,
	rawKey string,
) {
	if site, key, ok := workitems.ParseBrowseURL(rawKey); ok {
		if !hasConfiguredSite(eff.Workitems.Jira.Sites, site) {
			return
		}
		m := workitems.KeyMatch{Key: key, Site: site, Kind: workitems.MatchKindURL}
		o.linkMatch(ctx, workspaceID, sessionID, eff, m, workitems.LinkSourceMCPRead, workitems.LinkStateLinked, true)
		return
	}
	if workitems.ValidateJiraKey(rawKey) == nil {
		m := workitems.KeyMatch{Key: rawKey, Project: workitems.ProjectFromKey(rawKey), Kind: workitems.MatchKindKey}
		o.linkMatch(ctx, workspaceID, sessionID, eff, m, workitems.LinkSourceMCPRead, workitems.LinkStateLinked, true)
	}
}

func (o *workItemsObserver) extractAndUpsertSnapshot(
	ctx context.Context,
	workspaceID, sessionID string,
	eff *workspace.EffectiveConfig,
	output string,
	fetchedAt time.Time,
) {
	snapKey, snap, ok := workitems.ParseTranscriptSnapshot(output, eff.Workitems.Jira.Fields, fetchedAt)
	if !ok {
		o.malformedSnapshots.Add(1)
		return
	}
	m := workitems.KeyMatch{Key: snapKey, Project: workitems.ProjectFromKey(snapKey), Kind: workitems.MatchKindKey}
	itemID, resolved := o.resolveMatch(ctx, workspaceID, eff, m, true)
	if !resolved {
		return
	}
	if err := o.store.UpsertSnapshot(ctx, itemID, snap); err != nil {
		o.recordError(ctx, sessionID, err)
	}
}

func (o *workItemsObserver) handleSuggestedText(
	ctx context.Context,
	workspaceID, sessionID string,
	eff *workspace.EffectiveConfig,
	known *workitems.KnownProjects,
	text string,
) {
	if strings.TrimSpace(text) == "" {
		return
	}
	matches := workitems.DetectKeys(text, known, eff.Workitems.Jira.Sites)
	for _, m := range matches {
		o.linkMatch(ctx, workspaceID, sessionID, eff, m, workitems.LinkSourceMention, workitems.LinkStateSuggested, false)
	}
}

func (o *workItemsObserver) linkMatch(
	ctx context.Context,
	workspaceID, sessionID string,
	eff *workspace.EffectiveConfig,
	m workitems.KeyMatch,
	source workitems.LinkSource,
	state workitems.LinkState,
	allowCreate bool,
) {
	itemID, ok := o.resolveMatch(ctx, workspaceID, eff, m, allowCreate)
	if !ok {
		return
	}
	o.applyLink(ctx, sessionID, itemID, workitems.TargetSession, sessionID, source, state)
}

func (o *workItemsObserver) applyLink(
	ctx context.Context,
	sessionID, itemID string,
	targetKind workitems.LinkTargetKind,
	targetRef string,
	source workitems.LinkSource,
	state workitems.LinkState,
) {
	if _, err := o.store.LinkItem(ctx, &workitems.LinkInput{
		ItemID:     itemID,
		TargetKind: targetKind,
		TargetRef:  targetRef,
		Source:     source,
		State:      state,
	}); err != nil {
		o.recordError(ctx, sessionID, err)
	}
}

func (o *workItemsObserver) resolveMatch(
	ctx context.Context,
	workspaceID string,
	eff *workspace.EffectiveConfig,
	m workitems.KeyMatch,
	allowCreate bool,
) (string, bool) {
	if m.Kind == workitems.MatchKindURL {
		return o.resolveURLMatch(ctx, workspaceID, m.Site, m.Key, allowCreate)
	}
	localMatches, err := o.store.FindLocalByKey(ctx, workspaceID, m.Key)
	if err != nil {
		return "", false
	}
	if len(localMatches) == 1 {
		return localMatches[0].ItemID, true
	}
	jiraMatches, err := o.store.FindJiraByKey(ctx, m.Key)
	if err != nil {
		return "", false
	}
	if len(jiraMatches) == 1 {
		return jiraMatches[0].ItemID, true
	}
	if len(jiraMatches) > 1 || !allowCreate {
		return "", false
	}
	if len(eff.Workitems.Jira.Sites) != 1 {
		return "", false
	}
	item, _, err := o.store.GetOrCreateJiraItem(ctx, workspaceID, eff.Workitems.Jira.Sites[0], m.Key)
	if err != nil {
		return "", false
	}
	return item.ItemID, true
}

func (o *workItemsObserver) resolveURLMatch(
	ctx context.Context,
	workspaceID, site, key string,
	allowCreate bool,
) (string, bool) {
	if !allowCreate {
		jiraMatches, err := o.store.FindJiraByKey(ctx, key)
		if err != nil {
			return "", false
		}
		for _, jm := range jiraMatches {
			if strings.EqualFold(jm.ExternalSite, site) {
				return jm.ItemID, true
			}
		}
		return "", false
	}
	item, _, err := o.store.GetOrCreateJiraItem(ctx, workspaceID, site, key)
	if err != nil {
		return "", false
	}
	return item.ItemID, true
}

func matchMCPTool(rules []workspace.WorkitemsMCPToolConfig, toolName string) (workspace.WorkitemsMCPToolConfig, bool) {
	for _, r := range rules {
		if matched, err := path.Match(r.Match, toolName); err == nil && matched {
			return r, true
		}
	}
	return workspace.WorkitemsMCPToolConfig{}, false
}

func extractJSONStringField(rawInput, fieldName string) string {
	if strings.TrimSpace(rawInput) == "" || fieldName == "" {
		return ""
	}
	var obj map[string]any
	if json.Unmarshal([]byte(rawInput), &obj) != nil {
		return ""
	}
	v, ok := obj[fieldName]
	if !ok {
		return ""
	}
	s, ok := v.(string)
	if !ok {
		return ""
	}
	return strings.TrimSpace(s)
}

func (o *workItemsObserver) recordError(ctx context.Context, sessionID string, err error) {
	o.errors.Add(1)
	slog.WarnContext(ctx, "workitems observer failed",
		"error_code", string(errcode.CodeOf(err)),
		"session_id", sessionID,
	)
}
