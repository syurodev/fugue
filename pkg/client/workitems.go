package client

import (
	"context"
	"fmt"
	"time"

	"connectrpc.com/connect"

	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1/workitemsv1connect"
)

// TopicWorkitems and its event names mirror the host's durable workitems topic.
// Events carry metadata only; never sealed content.
const (
	TopicWorkitems = "workitems"

	WorkItemEventCreated         = "work_item_created"
	WorkItemEventSnapshotUpdated = "work_item_snapshot_updated"
	WorkItemEventLinked          = "work_item_linked"
	WorkItemEventLinkDismissed   = "work_item_link_dismissed"
	WorkItemEventRootsUpdated    = "work_item_roots_updated"
	WorkItemEventStepsUpdated    = "work_item_steps_updated"
	WorkItemEventNoteUpdated     = "work_item_note_updated"
	WorkItemEventStatusUpdated   = "work_item_status_updated"
	WorkItemEventArchived        = "work_item_archived"
	WorkItemEventRestored        = "work_item_restored"
	WorkItemEventPRUpdated       = "work_item_pr_updated"
)

// Public workitems Host API error codes (task-hub §9).
const (
	WorkitemsCodeNotFound           = "workitems.not_found"
	WorkitemsCodeRevisionConflict   = "workitems.revision_conflict"
	WorkitemsCodeInvalidKey         = "workitems.invalid_key"
	WorkitemsCodeRootNotInWorkspace = "workitems.root_not_in_workspace"
	WorkitemsCodeConfigInvalid      = "workitems.config_invalid"
)

// Work item kinds, status categories, list views, snapshot sources, and link enums.
const (
	WorkItemKindJira  = "jira"
	WorkItemKindLocal = "local"

	WorkItemStatusTodo       = "todo"
	WorkItemStatusInProgress = "in_progress"
	WorkItemStatusDone       = "done"

	WorkItemViewAll  = "all"
	WorkItemViewMine = "mine"

	WorkItemSnapshotOAuth      = "oauth"
	WorkItemSnapshotTranscript = "transcript"

	WorkItemTargetSession = "session"
	WorkItemTargetTeam    = "team"
	WorkItemTargetBranch  = "branch"
	WorkItemTargetPR      = "pr"

	WorkItemLinkSourcePrompt       = "prompt"
	WorkItemLinkSourceMCPRead      = "mcp_read"
	WorkItemLinkSourceBranch       = "branch"
	WorkItemLinkSourcePR           = "pr"
	WorkItemLinkSourceMention      = "mention"
	WorkItemLinkSourceManual       = "manual"
	WorkItemLinkSourceTeamProposal = "team_proposal"
	WorkItemLinkSourceTeamTask     = "team_task"

	WorkItemLinkStateLinked    = "linked"
	WorkItemLinkStateSuggested = "suggested"
	WorkItemLinkStateDismissed = "dismissed"
)

// WorkItemSnapshot holds the latest Jira snapshot for a Jira work item.
type WorkItemSnapshot struct {
	Source         string
	StatusName     string
	StatusCategory string
	FetchedAt      time.Time
	Title          string
	Assignee       string
	Fields         map[string]string
}

// WorkItemLink is a soft many-to-many link on a work item.
type WorkItemLink struct {
	LinkID     string
	ItemID     string
	TargetKind string
	TargetRef  string
	Source     string
	State      string
	FirstAt    time.Time
	LastAt     time.Time
}

// WorkItemStep is a checklist item on a work item.
type WorkItemStep struct {
	StepID   string
	Position int32
	Done     bool
	Content  string
}

// WorkItemStepInput describes one step when replacing a work item's checklist.
type WorkItemStepInput struct {
	StepID  string
	Done    bool
	Content string
}

// WorkItemNote holds the markdown note attached to a work item.
type WorkItemNote struct {
	Revision uint64
	Markdown string
}

// WorkItemRootInput describes one root in SetWorkItemRoots.
type WorkItemRootInput struct {
	RootName string
	Path     string
	Access   string
}

// SessionPlanStep is one step in a linked session's latest plan item.
type SessionPlanStep struct {
	Text   string
	Status string
}

// SessionPlan is the latest plan item of a session linked to a work item.
type SessionPlan struct {
	SessionID string
	ItemID    string
	UpdatedAt time.Time
	Steps     []SessionPlanStep
}

// WorkItemSummary is the list representation of a work item.
type WorkItemSummary struct {
	ItemID         string
	Kind           string
	ExternalKey    string
	ExternalSite   string
	BoardKey       string
	Key            string
	WorkspaceID    string
	StatusCategory string
	ArchivedAt     *time.Time
	Revision       uint64
	CreatedAt      time.Time
	UpdatedAt      time.Time
	VaultLocked    bool
	Title          string
	Snapshot       *WorkItemSnapshot
	PullRequests   []WorkItemPullRequest
}

// WorkItem is the full view of a work item.
type WorkItem struct {
	ItemID         string
	Kind           string
	ExternalKey    string
	ExternalSite   string
	BoardKey       string
	Key            string
	WorkspaceID    string
	StatusCategory string
	ArchivedAt     *time.Time
	Revision       uint64
	CreatedAt      time.Time
	UpdatedAt      time.Time
	VaultLocked    bool
	Title          string
	Roots          []string
	Snapshot       *WorkItemSnapshot
	Links          []WorkItemLink
	Steps          []WorkItemStep
	Note           *WorkItemNote
	SessionPlans   []SessionPlan
	PullRequests   []WorkItemPullRequest
	PRReaderState  string
	PRReaderHint   string
}

// WorkItemListPage is one page of ListWorkItems results.
type WorkItemListPage struct {
	Items         []WorkItemSummary
	NextCursor    string
	PRReaderState string
	PRReaderHint  string
}

// ListWorkItemsInput carries ListWorkItems filters.
type ListWorkItemsInput struct {
	WorkspaceID     string
	StatusCategory  string
	IncludeArchived bool
	View            string
	Cursor          string
	Limit           int32
}

// CreateLocalWorkItemInput carries CreateLocalWorkItem fields.
type CreateLocalWorkItemInput struct {
	CommandID      string
	WorkspaceID    string
	Title          string
	StatusCategory string
}

// LinkWorkItemInput carries LinkWorkItem fields. Set exactly one of ItemID, Key, or URL.
type LinkWorkItemInput struct {
	WorkspaceID string
	ItemID      string
	Key         string
	URL         string
	TargetKind  string
	TargetRef   string
}

// DismissWorkItemLinkInput carries DismissLink fields.
type DismissWorkItemLinkInput struct {
	ItemID     string
	TargetKind string
	TargetRef  string
}

// SetWorkItemRootsInput carries SetWorkItemRoots fields.
type SetWorkItemRootsInput struct {
	ItemID           string
	ExpectedRevision uint64
	Roots            []WorkItemRootInput
}

// WorkitemsCodeOf returns the public code carried in a failed workitems RPC error,
// for example workitems.revision_conflict.
func WorkitemsCodeOf(err error) (string, bool) {
	detail, ok := errorDetailOf(err)
	if !ok {
		return "", false
	}
	return detail.GetCode(), true
}

// ListWorkItems lists work items matching the optional filter and cursor.
func (c *Client) ListWorkItems(ctx context.Context, in *ListWorkItemsInput) (WorkItemListPage, error) {
	if in == nil {
		in = &ListWorkItemsInput{}
	}
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).ListWorkItems(ctx,
		connect.NewRequest(&workitemsv1.ListWorkItemsRequest{
			WorkspaceId:     in.WorkspaceID,
			StatusCategory:  workItemStatusToProto(in.StatusCategory),
			IncludeArchived: in.IncludeArchived,
			View:            workItemListViewToProto(in.View),
			Cursor:          in.Cursor,
			Limit:           in.Limit,
		}))
	if err != nil {
		return WorkItemListPage{}, fmt.Errorf("list work items: %w", err)
	}
	items := make([]WorkItemSummary, 0, len(res.Msg.GetItems()))
	for _, it := range res.Msg.GetItems() {
		items = append(items, workItemSummaryFromProto(it))
	}
	return WorkItemListPage{
		Items:         items,
		NextCursor:    res.Msg.GetNextCursor(),
		PRReaderState: workItemPRReaderStateFromProto(res.Msg.GetPrReaderState()),
		PRReaderHint:  res.Msg.GetPrReaderHint(),
	}, nil
}

// GetWorkItem returns a single work item by ID.
func (c *Client) GetWorkItem(ctx context.Context, itemID string) (WorkItem, error) {
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).GetWorkItem(ctx,
		connect.NewRequest(&workitemsv1.GetWorkItemRequest{ItemId: itemID}))
	if err != nil {
		return WorkItem{}, fmt.Errorf("get work item: %w", err)
	}
	out := workItemFromProto(res.Msg.GetItem())
	out.PRReaderState = workItemPRReaderStateFromProto(res.Msg.GetPrReaderState())
	out.PRReaderHint = res.Msg.GetPrReaderHint()
	return out, nil
}

// CreateLocalWorkItem creates a local work item with command_id idempotency.
func (c *Client) CreateLocalWorkItem(ctx context.Context, in CreateLocalWorkItemInput) (WorkItem, error) {
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).CreateLocalWorkItem(ctx,
		connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
			CommandId:      in.CommandID,
			WorkspaceId:    in.WorkspaceID,
			Title:          in.Title,
			StatusCategory: workItemStatusToProto(in.StatusCategory),
		}))
	if err != nil {
		return WorkItem{}, fmt.Errorf("create local work item: %w", err)
	}
	return workItemFromProto(res.Msg.GetItem()), nil
}

// LinkWorkItem resolves item_id, key, or Jira browse URL and creates a manual link.
func (c *Client) LinkWorkItem(ctx context.Context, in *LinkWorkItemInput) (WorkItemLink, error) {
	if in == nil {
		return WorkItemLink{}, fmt.Errorf("link work item: %w", errPutInputRequired)
	}
	req := &workitemsv1.LinkWorkItemRequest{
		WorkspaceId: in.WorkspaceID,
		TargetKind:  workItemTargetKindToProto(in.TargetKind),
		TargetRef:   in.TargetRef,
	}
	switch {
	case in.ItemID != "":
		req.ItemRef = &workitemsv1.LinkWorkItemRequest_ItemId{ItemId: in.ItemID}
	case in.Key != "":
		req.ItemRef = &workitemsv1.LinkWorkItemRequest_Key{Key: in.Key}
	case in.URL != "":
		req.ItemRef = &workitemsv1.LinkWorkItemRequest_Url{Url: in.URL}
	}
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).LinkWorkItem(ctx, connect.NewRequest(req))
	if err != nil {
		return WorkItemLink{}, fmt.Errorf("link work item: %w", err)
	}
	return workItemLinkFromProto(res.Msg.GetLink()), nil
}

// DismissWorkItemLink marks a link as dismissed.
func (c *Client) DismissWorkItemLink(ctx context.Context, in DismissWorkItemLinkInput) (WorkItemLink, error) {
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).DismissLink(ctx,
		connect.NewRequest(&workitemsv1.DismissLinkRequest{
			ItemId:     in.ItemID,
			TargetKind: workItemTargetKindToProto(in.TargetKind),
			TargetRef:  in.TargetRef,
		}))
	if err != nil {
		return WorkItemLink{}, fmt.Errorf("dismiss work item link: %w", err)
	}
	return workItemLinkFromProto(res.Msg.GetLink()), nil
}

// SetWorkItemRoots sets the work item's required roots, adding missing roots to the workspace first.
func (c *Client) SetWorkItemRoots(ctx context.Context, in SetWorkItemRootsInput) (WorkItem, error) {
	roots := make([]*workitemsv1.WorkItemRootInput, 0, len(in.Roots))
	for _, r := range in.Roots {
		roots = append(roots, &workitemsv1.WorkItemRootInput{
			RootName: r.RootName,
			Path:     r.Path,
			Access:   r.Access,
		})
	}
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).SetWorkItemRoots(ctx,
		connect.NewRequest(&workitemsv1.SetWorkItemRootsRequest{
			ItemId:           in.ItemID,
			ExpectedRevision: in.ExpectedRevision,
			Roots:            roots,
		}))
	if err != nil {
		return WorkItem{}, fmt.Errorf("set work item roots: %w", err)
	}
	return workItemFromProto(res.Msg.GetItem()), nil
}

// UpdateWorkItemSteps replaces a work item's checklist steps with CAS.
func (c *Client) UpdateWorkItemSteps(
	ctx context.Context,
	itemID string,
	expectedRevision uint64,
	steps []WorkItemStepInput,
) (WorkItem, error) {
	pbSteps := make([]*workitemsv1.WorkItemStepInput, 0, len(steps))
	for _, s := range steps {
		pbSteps = append(pbSteps, &workitemsv1.WorkItemStepInput{
			StepId:  s.StepID,
			Done:    s.Done,
			Content: s.Content,
		})
	}
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).UpdateSteps(ctx,
		connect.NewRequest(&workitemsv1.UpdateStepsRequest{
			ItemId:           itemID,
			ExpectedRevision: expectedRevision,
			Steps:            pbSteps,
		}))
	if err != nil {
		return WorkItem{}, fmt.Errorf("update work item steps: %w", err)
	}
	return workItemFromProto(res.Msg.GetItem()), nil
}

// UpdateWorkItemNote updates a work item's markdown note with CAS.
func (c *Client) UpdateWorkItemNote(
	ctx context.Context,
	itemID string,
	expectedRevision uint64,
	markdown string,
) (WorkItemNote, error) {
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).UpdateNote(ctx,
		connect.NewRequest(&workitemsv1.UpdateNoteRequest{
			ItemId:           itemID,
			ExpectedRevision: expectedRevision,
			Markdown:         markdown,
		}))
	if err != nil {
		return WorkItemNote{}, fmt.Errorf("update work item note: %w", err)
	}
	return WorkItemNote{
		Revision: res.Msg.GetNote().GetRevision(),
		Markdown: res.Msg.GetNote().GetMarkdown(),
	}, nil
}

// SetLocalWorkItemStatus updates status_category for a local work item with CAS.
func (c *Client) SetLocalWorkItemStatus(
	ctx context.Context,
	itemID string,
	expectedRevision uint64,
	status string,
) (WorkItem, error) {
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).SetLocalStatus(ctx,
		connect.NewRequest(&workitemsv1.SetLocalStatusRequest{
			ItemId:           itemID,
			ExpectedRevision: expectedRevision,
			StatusCategory:   workItemStatusToProto(status),
		}))
	if err != nil {
		return WorkItem{}, fmt.Errorf("set local work item status: %w", err)
	}
	return workItemFromProto(res.Msg.GetItem()), nil
}

// ArchiveWorkItem marks a work item as archived with CAS.
func (c *Client) ArchiveWorkItem(ctx context.Context, itemID string, expectedRevision uint64) (WorkItem, error) {
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).ArchiveWorkItem(ctx,
		connect.NewRequest(&workitemsv1.ArchiveWorkItemRequest{
			ItemId:           itemID,
			ExpectedRevision: expectedRevision,
		}))
	if err != nil {
		return WorkItem{}, fmt.Errorf("archive work item: %w", err)
	}
	return workItemFromProto(res.Msg.GetItem()), nil
}

// RestoreWorkItem clears archived_at on a work item with CAS.
func (c *Client) RestoreWorkItem(ctx context.Context, itemID string, expectedRevision uint64) (WorkItem, error) {
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).RestoreWorkItem(ctx,
		connect.NewRequest(&workitemsv1.RestoreWorkItemRequest{
			ItemId:           itemID,
			ExpectedRevision: expectedRevision,
		}))
	if err != nil {
		return WorkItem{}, fmt.Errorf("restore work item: %w", err)
	}
	return workItemFromProto(res.Msg.GetItem()), nil
}
