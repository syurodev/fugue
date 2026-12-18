package app

// F11.10b tasks service (host-api v0.17 §5.3, Q-175 A): the Host API surface
// of the team channel. PageChannel serves the lines a local client may read —
// the content opens from the sealed source payloads, so the whole read fails
// closed while the vault is locked. The user post lives in
// tasks_channel_post.go; the user's stop/restart controls in
// team_task_controls.go.

import (
	"context"
	"errors"
	"sync"

	"github.com/syurodev/fugue/internal/gitops"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workspace"
)

// TasksRequestMaxBytes bounds one tasks RPC request on the wire: the post
// text is capped at 4 KiB and the rest of the arguments are identifiers.
const TasksRequestMaxBytes = 16 * 1024

// ChannelLineView is one line of a PageChannel page (§5.3): the metadata of
// the team_channel_messages row plus the attempt of its source task and the
// content opened from the sealed source payload.
type ChannelLineView struct {
	ChannelSeq      int64  `json:"channel_seq"`
	Kind            string `json:"kind"`
	SenderKind      string `json:"sender_kind"`
	SenderTaskID    string `json:"sender_task_id,omitempty"`
	RecipientTaskID string `json:"recipient_task_id,omitempty"`
	ThreadRoot      string `json:"thread_root_task_id,omitempty"`
	Attempt         uint32 `json:"attempt"`
	SourceSeq       int64  `json:"source_seq"`
	CreatedAt       int64  `json:"created_at"`
	Content         string `json:"content,omitempty"`
}

// taskApprovalRefPayload is the sealed payload of TaskApprovalRequested and
// TaskApprovalResolved (Q-178 A): only a reference — the interaction request,
// the tool, and, once resolved, the outcome. The request and answer content
// never leaves the approvals inbox (interaction §7, VR-05).
type taskApprovalRefPayload struct {
	RequestID string `json:"request_id"`
	Tool      string `json:"tool"`
	Outcome   string `json:"outcome,omitempty"`
}

// TasksService serves the channel Host API, team read model, recovery,
// follow-up and the user's task stop/restart controls.
type TasksService struct {
	store             *vendorstore.Store
	sessions          taskSessions
	vault             *vault.Service
	clk               clock.Clock
	ids               ids.Generator
	workspaces        *workspace.Service
	git               *gitops.Manager
	repoCache         repoChoiceCache
	dataDir           string
	teamTasks         *teamTaskService
	interactions      *InteractionService
	workItemLinks     *teamWorkItemLinks
	proposalFacts     proposalFactsSource
	board             boardState
	dedupMu           sync.Mutex
	dedup             map[string]tasksDedupEntry
	dedupOrder        []string
	recoverDedup      map[string]recoverTaskDedupEntry
	recoverDedupOrder []string
	followUp          followUpState
	stopControls      taskControlState
	restartControls   taskControlState
}

// NewTasksService builds the service; the host wires it with the team
// services so the port and the store are shared.
func NewTasksService(store *vendorstore.Store, sessions taskSessions, v *vault.Service, clk clock.Clock, gen ids.Generator) *TasksService {
	return &TasksService{
		store: store, sessions: sessions, vault: v, clk: clk, ids: gen,
		dedup:        make(map[string]tasksDedupEntry, 16),
		recoverDedup: make(map[string]recoverTaskDedupEntry, 16),
	}
}

// RegisterTeamChannel registers one team's channel topic from outside the
// startup enumeration (F11.10b tests; a team created outside the decide path
// would otherwise have no topic to subscribe to).
func (rt *HostRuntime) RegisterTeamChannel(teamID string) {
	if rt.teamChannels != nil {
		rt.teamChannels.RegisterTeam(teamID)
	}
}

// TasksService accessor for the host API handlers; unavailable before the
// vendor runtime composes.
func (rt *HostRuntime) TasksService() (*TasksService, error) {
	if rt.tasksService == nil {
		return nil, errcode.New(errcode.Unavailable, "the tasks service is unavailable")
	}
	return rt.tasksService, nil
}

// PageChannel pages one team's channel (§5.3): without thread_task_id the
// general channel, with it that task's thread; newest first, before/since as
// exclusive cursors. Fails closed while the vault is locked.
func (s *TasksService) PageChannel(ctx context.Context, teamID, threadTaskID string, before, since int64, limit int) ([]ChannelLineView, error) {
	if err := s.pageChannelGate(); err != nil {
		return nil, err
	}
	q, err := s.pageChannelQuery(ctx, teamID, threadTaskID, before, since, limit)
	if err != nil {
		return nil, err
	}
	rows, err := s.store.TeamChannelMessages(ctx, teamID, q)
	if err != nil {
		return nil, boundaryError("read the team channel", err)
	}
	bySeq, err := s.sourceEvents(ctx, teamID)
	if err != nil {
		return nil, err
	}
	out := make([]ChannelLineView, 0, len(rows))
	for i := range rows {
		row := &rows[i]
		src := bySeq[row.SourceSeq]
		raw, err := s.store.OpenTeamEventPayload(ctx, teamID, row.SourceSeq)
		if err != nil {
			return nil, boundaryError("open the channel payload", err)
		}
		out = append(out, ChannelLineView{
			ChannelSeq:      row.ChannelSeq,
			Kind:            row.Kind,
			SenderKind:      row.SenderKind,
			SenderTaskID:    row.SenderTaskID,
			RecipientTaskID: row.RecipientTaskID,
			ThreadRoot:      row.ThreadRoot,
			Attempt:         channelAttemptOf(row, src),
			SourceSeq:       row.SourceSeq,
			CreatedAt:       row.CreatedAt,
			Content:         channelContentText(row, src, raw),
		})
	}
	return out, nil
}

// pageChannelGate fails the page closed while the vault is locked (§5.3).
func (s *TasksService) pageChannelGate() error {
	if s.vault == nil || s.vault.Snapshot().State != vault.StateUnlocked {
		return errcode.New(errcode.Unavailable, "the vault is locked; channel content is unavailable")
	}
	return nil
}

// pageChannelQuery validates the paging arguments and resolves the thread
// scope: without thread_task_id the general channel, with it that task's
// thread (§5.3).
func (s *TasksService) pageChannelQuery(ctx context.Context, teamID, threadTaskID string, before, since int64, limit int) (vendorstore.TeamChannelPageQuery, error) {
	if teamID == "" {
		return vendorstore.TeamChannelPageQuery{}, errcode.New(errcode.TasksTeamNotFound, "team_id is required")
	}
	if before < 0 || since < 0 {
		return vendorstore.TeamChannelPageQuery{}, errcode.New(errcode.InvalidArgument, "before and since must be non-negative")
	}
	if before > 0 && since > 0 && since >= before {
		return vendorstore.TeamChannelPageQuery{}, errcode.New(errcode.InvalidArgument, "since must be below before")
	}
	if limit <= 0 {
		limit = 100
	}
	if limit > 500 {
		limit = 500
	}
	q := vendorstore.TeamChannelPageQuery{Before: before, Since: since, Limit: limit}
	_, tasks, err := s.store.TeamSnapshot(ctx, teamID)
	if err != nil {
		return vendorstore.TeamChannelPageQuery{}, s.teamReadError(err)
	}
	if threadTaskID == "" {
		return q, nil
	}
	if _, ok := findTask(tasks, threadTaskID); !ok {
		return vendorstore.TeamChannelPageQuery{}, errcode.New(errcode.TasksTaskNotFound, "the team task does not exist in this team")
	}
	q.ThreadRoots = []string{vendorstore.ThreadRootTaskID(threadTaskID)}
	return q, nil
}

// sourceEvents maps the team's event sequences to their metadata, so a page
// can name the attempt and the failure code of its lines.
func (s *TasksService) sourceEvents(ctx context.Context, teamID string) (map[int64]*vendorstore.RecordedTeamEvent, error) {
	events, err := s.store.TeamEventsSince(ctx, teamID, 0, teamEventScanLimit)
	if err != nil {
		return nil, boundaryError("read the team events", err)
	}
	bySeq := make(map[int64]*vendorstore.RecordedTeamEvent, len(events))
	for i := range events {
		bySeq[events[i].Sequence] = &events[i]
	}
	return bySeq, nil
}

// teamReadError maps store errors to the tasks codes.
func (s *TasksService) teamReadError(err error) error {
	if errors.Is(err, vendorstore.ErrTeamNotFound) {
		return errcode.New(errcode.TasksTeamNotFound, "the team does not exist")
	}
	return boundaryError("read the team", err)
}
