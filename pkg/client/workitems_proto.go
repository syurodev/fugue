package client

import (
	"time"

	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
)

func workItemStatusToProto(s string) workitemsv1.WorkItemStatusCategory {
	switch s {
	case WorkItemStatusTodo:
		return workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO
	case WorkItemStatusInProgress:
		return workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_IN_PROGRESS
	case WorkItemStatusDone:
		return workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_DONE
	default:
		return workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_UNSPECIFIED
	}
}

func workItemStatusFromProto(s workitemsv1.WorkItemStatusCategory) string {
	switch s {
	case workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO:
		return WorkItemStatusTodo
	case workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_IN_PROGRESS:
		return WorkItemStatusInProgress
	case workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_DONE:
		return WorkItemStatusDone
	case workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_UNSPECIFIED:
		return ""
	default:
		return ""
	}
}

func workItemKindFromProto(k workitemsv1.WorkItemKind) string {
	switch k {
	case workitemsv1.WorkItemKind_WORK_ITEM_KIND_JIRA:
		return WorkItemKindJira
	case workitemsv1.WorkItemKind_WORK_ITEM_KIND_LOCAL:
		return WorkItemKindLocal
	case workitemsv1.WorkItemKind_WORK_ITEM_KIND_UNSPECIFIED:
		return ""
	default:
		return ""
	}
}

func workItemListViewToProto(v string) workitemsv1.WorkItemListView {
	switch v {
	case WorkItemViewAll:
		return workitemsv1.WorkItemListView_WORK_ITEM_LIST_VIEW_ALL
	case WorkItemViewMine:
		return workitemsv1.WorkItemListView_WORK_ITEM_LIST_VIEW_MINE
	default:
		return workitemsv1.WorkItemListView_WORK_ITEM_LIST_VIEW_UNSPECIFIED
	}
}

func workItemTargetKindToProto(k string) workitemsv1.WorkItemLinkTargetKind {
	switch k {
	case WorkItemTargetSession:
		return workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION
	case WorkItemTargetTeam:
		return workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_TEAM
	case WorkItemTargetBranch:
		return workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_BRANCH
	case WorkItemTargetPR:
		return workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_PR
	default:
		return workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_UNSPECIFIED
	}
}

func workItemTargetKindFromProto(k workitemsv1.WorkItemLinkTargetKind) string {
	switch k {
	case workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION:
		return WorkItemTargetSession
	case workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_TEAM:
		return WorkItemTargetTeam
	case workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_BRANCH:
		return WorkItemTargetBranch
	case workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_PR:
		return WorkItemTargetPR
	case workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_UNSPECIFIED:
		return ""
	default:
		return ""
	}
}

func workItemSnapshotSourceFromProto(s workitemsv1.WorkItemSnapshotSource) string {
	switch s {
	case workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_OAUTH:
		return WorkItemSnapshotOAuth
	case workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_TRANSCRIPT:
		return WorkItemSnapshotTranscript
	case workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_UNSPECIFIED:
		return ""
	default:
		return ""
	}
}

func workItemLinkSourceFromProto(s workitemsv1.WorkItemLinkSource) string {
	switch s {
	case workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_PROMPT:
		return WorkItemLinkSourcePrompt
	case workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MCP_READ:
		return WorkItemLinkSourceMCPRead
	case workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_BRANCH:
		return WorkItemLinkSourceBranch
	case workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_PR:
		return WorkItemLinkSourcePR
	case workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MENTION:
		return WorkItemLinkSourceMention
	case workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MANUAL:
		return WorkItemLinkSourceManual
	case workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_TEAM_PROPOSAL:
		return WorkItemLinkSourceTeamProposal
	case workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_TEAM_TASK:
		return WorkItemLinkSourceTeamTask
	case workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_UNSPECIFIED:
		return ""
	default:
		return ""
	}
}

func workItemLinkStateFromProto(st workitemsv1.WorkItemLinkState) string {
	switch st {
	case workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_LINKED:
		return WorkItemLinkStateLinked
	case workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_SUGGESTED:
		return WorkItemLinkStateSuggested
	case workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_DISMISSED:
		return WorkItemLinkStateDismissed
	case workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_UNSPECIFIED:
		return ""
	default:
		return ""
	}
}

func workItemSnapshotFromProto(s *workitemsv1.WorkItemSnapshot) *WorkItemSnapshot {
	if s == nil {
		return nil
	}
	var fetchedAt time.Time
	if s.GetFetchedAt() != nil {
		fetchedAt = s.GetFetchedAt().AsTime()
	}
	return &WorkItemSnapshot{
		Source:         workItemSnapshotSourceFromProto(s.GetSource()),
		StatusName:     s.GetStatusName(),
		StatusCategory: workItemStatusFromProto(s.GetStatusCategory()),
		FetchedAt:      fetchedAt,
		Title:          s.GetTitle(),
		Assignee:       s.GetAssignee(),
		Fields:         s.GetFields(),
	}
}

func workItemLinkFromProto(l *workitemsv1.WorkItemLink) WorkItemLink {
	if l == nil {
		return WorkItemLink{}
	}
	var firstAt, lastAt time.Time
	if l.GetFirstAt() != nil {
		firstAt = l.GetFirstAt().AsTime()
	}
	if l.GetLastAt() != nil {
		lastAt = l.GetLastAt().AsTime()
	}
	return WorkItemLink{
		LinkID:     l.GetLinkId(),
		ItemID:     l.GetItemId(),
		TargetKind: workItemTargetKindFromProto(l.GetTargetKind()),
		TargetRef:  l.GetTargetRef(),
		Source:     workItemLinkSourceFromProto(l.GetSource()),
		State:      workItemLinkStateFromProto(l.GetState()),
		FirstAt:    firstAt,
		LastAt:     lastAt,
	}
}

func workItemSummaryFromProto(w *workitemsv1.WorkItemSummary) WorkItemSummary {
	if w == nil {
		return WorkItemSummary{}
	}
	var archivedAt *time.Time
	if w.GetArchivedAt() != nil {
		t := w.GetArchivedAt().AsTime()
		archivedAt = &t
	}
	return WorkItemSummary{
		ItemID:         w.GetItemId(),
		Kind:           workItemKindFromProto(w.GetKind()),
		ExternalKey:    w.GetExternalKey(),
		ExternalSite:   w.GetExternalSite(),
		BoardKey:       w.GetBoardKey(),
		Key:            w.GetKey(),
		WorkspaceID:    w.GetWorkspaceId(),
		StatusCategory: workItemStatusFromProto(w.GetStatusCategory()),
		ArchivedAt:     archivedAt,
		Revision:       w.GetRevision(),
		CreatedAt:      w.GetCreatedAt().AsTime(),
		UpdatedAt:      w.GetUpdatedAt().AsTime(),
		VaultLocked:    w.GetVaultLocked(),
		Title:          w.GetTitle(),
		Snapshot:       workItemSnapshotFromProto(w.GetSnapshot()),
		PullRequests:   workItemPRsFromProto(w.GetPullRequests()),
	}
}

func workItemFromProto(w *workitemsv1.WorkItem) WorkItem {
	if w == nil {
		return WorkItem{}
	}
	var archivedAt *time.Time
	if w.GetArchivedAt() != nil {
		t := w.GetArchivedAt().AsTime()
		archivedAt = &t
	}
	links := make([]WorkItemLink, 0, len(w.GetLinks()))
	for _, l := range w.GetLinks() {
		links = append(links, workItemLinkFromProto(l))
	}
	steps := make([]WorkItemStep, 0, len(w.GetSteps()))
	for _, st := range w.GetSteps() {
		steps = append(steps, WorkItemStep{
			StepID:   st.GetStepId(),
			Position: st.GetPosition(),
			Done:     st.GetDone(),
			Content:  st.GetContent(),
		})
	}
	var note *WorkItemNote
	if w.GetNote() != nil {
		note = &WorkItemNote{
			Revision: w.GetNote().GetRevision(),
			Markdown: w.GetNote().GetMarkdown(),
		}
	}
	return WorkItem{
		ItemID:         w.GetItemId(),
		Kind:           workItemKindFromProto(w.GetKind()),
		ExternalKey:    w.GetExternalKey(),
		ExternalSite:   w.GetExternalSite(),
		BoardKey:       w.GetBoardKey(),
		Key:            w.GetKey(),
		WorkspaceID:    w.GetWorkspaceId(),
		StatusCategory: workItemStatusFromProto(w.GetStatusCategory()),
		ArchivedAt:     archivedAt,
		Revision:       w.GetRevision(),
		CreatedAt:      w.GetCreatedAt().AsTime(),
		UpdatedAt:      w.GetUpdatedAt().AsTime(),
		VaultLocked:    w.GetVaultLocked(),
		Title:          w.GetTitle(),
		Roots:          w.GetRoots(),
		Snapshot:       workItemSnapshotFromProto(w.GetSnapshot()),
		Links:          links,
		Steps:          steps,
		Note:           note,
		SessionPlans:   sessionPlansFromProto(w.GetSessionPlans()),
		PullRequests:   workItemPRsFromProto(w.GetPullRequests()),
	}
}

func sessionPlansFromProto(in []*workitemsv1.SessionPlan) []SessionPlan {
	plans := make([]SessionPlan, 0, len(in))
	for _, p := range in {
		steps := make([]SessionPlanStep, 0, len(p.GetSteps()))
		for _, st := range p.GetSteps() {
			steps = append(steps, SessionPlanStep{
				Text:   st.GetText(),
				Status: st.GetStatus(),
			})
		}
		var updatedAt time.Time
		if p.GetUpdatedAt() != nil {
			updatedAt = p.GetUpdatedAt().AsTime()
		}
		plans = append(plans, SessionPlan{
			SessionID: p.GetSessionId(),
			ItemID:    p.GetItemId(),
			UpdatedAt: updatedAt,
			Steps:     steps,
		})
	}
	return plans
}

func workItemPRReaderStateFromProto(s workitemsv1.WorkItemPRReaderState) string {
	switch s {
	case workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_OK:
		return WorkItemPRReaderStateOK
	case workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_GH_MISSING:
		return WorkItemPRReaderStateGHMissing
	case workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_GH_LOGGED_OUT:
		return WorkItemPRReaderStateGHLoggedOut
	case workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_UNSPECIFIED:
		return ""
	default:
		return ""
	}
}

func workItemCombinedCIFromProto(ci workitemsv1.WorkItemCombinedCI) string {
	switch ci {
	case workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_NONE:
		return WorkItemCombinedCINone
	case workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_SUCCESS:
		return WorkItemCombinedCISuccess
	case workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_PENDING:
		return WorkItemCombinedCIPending
	case workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_FAILURE:
		return WorkItemCombinedCIFailure
	case workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_UNSPECIFIED:
		return ""
	default:
		return ""
	}
}

func workItemPRsFromProto(in []*workitemsv1.WorkItemPullRequest) []WorkItemPullRequest {
	if len(in) == 0 {
		return nil
	}
	out := make([]WorkItemPullRequest, 0, len(in))
	for _, p := range in {
		var updatedAt time.Time
		if p.GetUpdatedAt() != nil {
			updatedAt = p.GetUpdatedAt().AsTime()
		}
		out = append(out, WorkItemPullRequest{
			Repo:           p.GetRepo(),
			Number:         p.GetNumber(),
			URL:            p.GetUrl(),
			Title:          p.GetTitle(),
			State:          p.GetState(),
			Draft:          p.GetDraft(),
			ReviewDecision: p.GetReviewDecision(),
			CombinedCI:     workItemCombinedCIFromProto(p.GetCombinedCi()),
			UpdatedAt:      updatedAt,
		})
	}
	return out
}
