package hostapi

import (
	"math"

	"google.golang.org/protobuf/types/known/timestamppb"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
)

func workItemKindToProto(k app.WorkItemKind) workitemsv1.WorkItemKind {
	switch k {
	case app.WorkItemKindJira:
		return workitemsv1.WorkItemKind_WORK_ITEM_KIND_JIRA
	case app.WorkItemKindLocal:
		return workitemsv1.WorkItemKind_WORK_ITEM_KIND_LOCAL
	default:
		return workitemsv1.WorkItemKind_WORK_ITEM_KIND_UNSPECIFIED
	}
}

func workItemStatusCategoryFromProto(s workitemsv1.WorkItemStatusCategory, allowEmpty bool) (app.WorkItemStatusCategory, error) {
	switch s {
	case workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_UNSPECIFIED:
		if allowEmpty {
			return "", nil
		}
		return "", errcode.New(errcode.InvalidArgument, "status_category is required")
	case workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO:
		return app.WorkItemStatusTodo, nil
	case workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_IN_PROGRESS:
		return app.WorkItemStatusInProgress, nil
	case workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_DONE:
		return app.WorkItemStatusDone, nil
	default:
		return "", errcode.New(errcode.InvalidArgument, "unknown status_category")
	}
}

func workItemStatusCategoryToProto(s app.WorkItemStatusCategory) workitemsv1.WorkItemStatusCategory {
	switch s {
	case app.WorkItemStatusTodo:
		return workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO
	case app.WorkItemStatusInProgress:
		return workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_IN_PROGRESS
	case app.WorkItemStatusDone:
		return workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_DONE
	default:
		return workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_UNSPECIFIED
	}
}

func workItemListViewFromProto(v workitemsv1.WorkItemListView) (app.WorkItemListView, error) {
	switch v {
	case workitemsv1.WorkItemListView_WORK_ITEM_LIST_VIEW_UNSPECIFIED,
		workitemsv1.WorkItemListView_WORK_ITEM_LIST_VIEW_ALL:
		return app.WorkItemViewAll, nil
	case workitemsv1.WorkItemListView_WORK_ITEM_LIST_VIEW_MINE:
		return app.WorkItemViewMine, nil
	default:
		return "", errcode.New(errcode.InvalidArgument, "unknown list view")
	}
}

func workItemSnapshotSourceToProto(s app.WorkItemSnapshotSource) workitemsv1.WorkItemSnapshotSource {
	switch s {
	case app.WorkItemSourceOAuth:
		return workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_OAUTH
	case app.WorkItemSourceTranscript:
		return workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_TRANSCRIPT
	default:
		return workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_UNSPECIFIED
	}
}

func workItemTargetKindFromProto(k workitemsv1.WorkItemLinkTargetKind) (app.WorkItemLinkTargetKind, error) {
	switch k {
	case workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION:
		return app.WorkItemTargetSession, nil
	case workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_TEAM:
		return app.WorkItemTargetTeam, nil
	case workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_BRANCH:
		return app.WorkItemTargetBranch, nil
	case workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_PR:
		return app.WorkItemTargetPR, nil
	case workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_UNSPECIFIED:
		return "", errcode.New(errcode.InvalidArgument, "target_kind is required")
	default:
		return "", errcode.New(errcode.InvalidArgument, "unknown target_kind")
	}
}

func workItemTargetKindToProto(k app.WorkItemLinkTargetKind) workitemsv1.WorkItemLinkTargetKind {
	switch k {
	case app.WorkItemTargetSession:
		return workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION
	case app.WorkItemTargetTeam:
		return workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_TEAM
	case app.WorkItemTargetBranch:
		return workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_BRANCH
	case app.WorkItemTargetPR:
		return workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_PR
	default:
		return workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_UNSPECIFIED
	}
}

func workItemLinkSourceToProto(s app.WorkItemLinkSource) workitemsv1.WorkItemLinkSource {
	switch s {
	case app.WorkItemLinkSourcePrompt:
		return workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_PROMPT
	case app.WorkItemLinkSourceMCPRead:
		return workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MCP_READ
	case app.WorkItemLinkSourceBranch:
		return workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_BRANCH
	case app.WorkItemLinkSourcePR:
		return workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_PR
	case app.WorkItemLinkSourceMention:
		return workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MENTION
	case app.WorkItemLinkSourceManual:
		return workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MANUAL
	case app.WorkItemLinkSourceTeamProposal:
		return workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_TEAM_PROPOSAL
	case app.WorkItemLinkSourceTeamTask:
		return workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_TEAM_TASK
	default:
		return workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_UNSPECIFIED
	}
}

func workItemLinkStateToProto(st app.WorkItemLinkState) workitemsv1.WorkItemLinkState {
	switch st {
	case app.WorkItemLinkStateLinked:
		return workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_LINKED
	case app.WorkItemLinkStateSuggested:
		return workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_SUGGESTED
	case app.WorkItemLinkStateDismissed:
		return workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_DISMISSED
	default:
		return workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_UNSPECIFIED
	}
}

func workItemSnapshotToProto(s *app.WorkItemSnapshot) *workitemsv1.WorkItemSnapshot {
	if s == nil {
		return nil
	}
	var fields map[string]string
	if len(s.Fields) > 0 {
		fields = make(map[string]string, len(s.Fields))
		for k, v := range s.Fields {
			fields[k] = v
		}
	}
	return &workitemsv1.WorkItemSnapshot{
		Source:         workItemSnapshotSourceToProto(s.Source),
		StatusName:     s.StatusName,
		StatusCategory: workItemStatusCategoryToProto(s.StatusCategory),
		FetchedAt:      timestamppb.New(s.FetchedAt),
		Title:          s.Title,
		Assignee:       s.Assignee,
		Fields:         fields,
	}
}

func workItemLinkToProto(l *app.WorkItemLink) *workitemsv1.WorkItemLink {
	if l == nil {
		return nil
	}
	return &workitemsv1.WorkItemLink{
		LinkId:     l.LinkID,
		ItemId:     l.ItemID,
		TargetKind: workItemTargetKindToProto(l.TargetKind),
		TargetRef:  l.TargetRef,
		Source:     workItemLinkSourceToProto(l.Source),
		State:      workItemLinkStateToProto(l.State),
		FirstAt:    timestamppb.New(l.FirstAt),
		LastAt:     timestamppb.New(l.LastAt),
	}
}

func workItemNoteToProto(n *app.WorkItemNote) *workitemsv1.WorkItemNote {
	if n == nil {
		return nil
	}
	return &workitemsv1.WorkItemNote{
		Revision: n.Revision,
		Markdown: n.Markdown,
	}
}

func workItemSummaryToProto(w *app.WorkItemSummary) *workitemsv1.WorkItemSummary {
	var archivedAt *timestamppb.Timestamp
	if w.ArchivedAt != nil {
		archivedAt = timestamppb.New(*w.ArchivedAt)
	}
	return &workitemsv1.WorkItemSummary{
		ItemId:         w.ItemID,
		Kind:           workItemKindToProto(w.Kind),
		ExternalKey:    w.ExternalKey,
		ExternalSite:   w.ExternalSite,
		BoardKey:       w.BoardKey,
		Key:            w.Key(),
		WorkspaceId:    w.WorkspaceID,
		StatusCategory: workItemStatusCategoryToProto(w.StatusCategory),
		ArchivedAt:     archivedAt,
		Revision:       w.Revision,
		CreatedAt:      timestamppb.New(w.CreatedAt),
		UpdatedAt:      timestamppb.New(w.UpdatedAt),
		VaultLocked:    w.VaultLocked,
		Title:          w.Title,
		Snapshot:       workItemSnapshotToProto(w.Snapshot),
		PullRequests:   workItemPRsToProto(w.PullRequests),
	}
}

func workItemDetailToProto(d *app.WorkItemDetail) *workitemsv1.WorkItem {
	out := workItemToProto(&d.WorkItem)
	out.PullRequests = workItemPRsToProto(d.PullRequests)
	if len(d.SessionPlans) > 0 {
		out.SessionPlans = make([]*workitemsv1.SessionPlan, 0, len(d.SessionPlans))
		for i := range d.SessionPlans {
			p := &d.SessionPlans[i]
			steps := make([]*workitemsv1.SessionPlanStep, 0, len(p.Steps))
			for _, st := range p.Steps {
				steps = append(steps, &workitemsv1.SessionPlanStep{
					Text:   st.Text,
					Status: st.Status,
				})
			}
			var updatedAt *timestamppb.Timestamp
			if !p.UpdatedAt.IsZero() {
				updatedAt = timestamppb.New(p.UpdatedAt)
			}
			out.SessionPlans = append(out.SessionPlans, &workitemsv1.SessionPlan{
				SessionId: p.SessionID,
				ItemId:    p.ItemID,
				UpdatedAt: updatedAt,
				Steps:     steps,
			})
		}
	}
	return out
}

func workItemToProto(w *app.WorkItem) *workitemsv1.WorkItem {
	var archivedAt *timestamppb.Timestamp
	if w.ArchivedAt != nil {
		archivedAt = timestamppb.New(*w.ArchivedAt)
	}
	links := make([]*workitemsv1.WorkItemLink, 0, len(w.Links))
	for i := range w.Links {
		links = append(links, workItemLinkToProto(&w.Links[i]))
	}
	steps := make([]*workitemsv1.WorkItemStep, 0, len(w.Steps))
	for i := range w.Steps {
		st := &w.Steps[i]
		steps = append(steps, &workitemsv1.WorkItemStep{
			StepId:   st.StepID,
			Position: int32(min(max(st.Position, 0), math.MaxInt32)),
			Done:     st.Done,
			Content:  st.Content,
		})
	}
	return &workitemsv1.WorkItem{
		ItemId:         w.ItemID,
		Kind:           workItemKindToProto(w.Kind),
		ExternalKey:    w.ExternalKey,
		ExternalSite:   w.ExternalSite,
		BoardKey:       w.BoardKey,
		Key:            w.Key(),
		WorkspaceId:    w.WorkspaceID,
		StatusCategory: workItemStatusCategoryToProto(w.StatusCategory),
		ArchivedAt:     archivedAt,
		Revision:       w.Revision,
		CreatedAt:      timestamppb.New(w.CreatedAt),
		UpdatedAt:      timestamppb.New(w.UpdatedAt),
		VaultLocked:    w.VaultLocked,
		Title:          w.Title,
		Roots:          w.Roots,
		Snapshot:       workItemSnapshotToProto(w.Snapshot),
		Links:          links,
		Steps:          steps,
		Note:           workItemNoteToProto(w.Note),
	}
}

func workItemRootInputsFromProto(in []*workitemsv1.WorkItemRootInput) []app.WorkItemRootInput {
	out := make([]app.WorkItemRootInput, 0, len(in))
	for _, r := range in {
		out = append(out, app.WorkItemRootInput{
			RootName: r.GetRootName(),
			Path:     r.GetPath(),
			Access:   r.GetAccess(),
		})
	}
	return out
}

func workItemStepInputsFromProto(in []*workitemsv1.WorkItemStepInput) []app.WorkItemStepInput {
	out := make([]app.WorkItemStepInput, 0, len(in))
	for _, s := range in {
		out = append(out, app.WorkItemStepInput{
			StepID:  s.GetStepId(),
			Done:    s.GetDone(),
			Content: s.GetContent(),
		})
	}
	return out
}

func workItemPRReaderStateToProto(s app.WorkItemPRReaderState) workitemsv1.WorkItemPRReaderState {
	switch s {
	case app.WorkItemPRReaderStateOK:
		return workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_OK
	case app.WorkItemPRReaderStateGHMissing:
		return workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_GH_MISSING
	case app.WorkItemPRReaderStateGHLoggedOut:
		return workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_GH_LOGGED_OUT
	default:
		return workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_UNSPECIFIED
	}
}

func workItemCombinedCIToProto(ci app.WorkItemCombinedCI) workitemsv1.WorkItemCombinedCI {
	switch ci {
	case app.WorkItemCombinedCINone:
		return workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_NONE
	case app.WorkItemCombinedCISuccess:
		return workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_SUCCESS
	case app.WorkItemCombinedCIPending:
		return workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_PENDING
	case app.WorkItemCombinedCIFailure:
		return workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_FAILURE
	default:
		return workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_UNSPECIFIED
	}
}

func workItemPRsToProto(prs []app.WorkItemPullRequest) []*workitemsv1.WorkItemPullRequest {
	if len(prs) == 0 {
		return nil
	}
	out := make([]*workitemsv1.WorkItemPullRequest, 0, len(prs))
	for i := range prs {
		pr := &prs[i]
		var updatedAt *timestamppb.Timestamp
		if !pr.UpdatedAt.IsZero() {
			updatedAt = timestamppb.New(pr.UpdatedAt)
		}
		out = append(out, &workitemsv1.WorkItemPullRequest{
			Repo:           pr.Repo,
			Number:         int32(min(max(pr.Number, 0), math.MaxInt32)),
			Url:            pr.URL,
			Title:          pr.Title,
			State:          pr.State,
			Draft:          pr.Draft,
			ReviewDecision: pr.ReviewDecision,
			CombinedCi:     workItemCombinedCIToProto(pr.CombinedCI),
			UpdatedAt:      updatedAt,
		})
	}
	return out
}
