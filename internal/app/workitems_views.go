package app

import (
	"time"

	"github.com/syurodev/fugue/internal/workitems"
)

// SessionPlanStep is one step in an agent session's latest plan item.
type SessionPlanStep struct {
	Text   string
	Status string
}

// SessionPlan is the latest plan item of a session linked to a work item (read-only).
type SessionPlan struct {
	SessionID string
	ItemID    string
	UpdatedAt time.Time
	Steps     []SessionPlanStep
}

// WorkItemDetail is the GetWorkItem view including read-only linked session plans
// and cached GitHub pull requests.
type WorkItemDetail struct {
	WorkItem
	SessionPlans  []SessionPlan
	PullRequests  []WorkItemPullRequest
	PRReaderState WorkItemPRReaderState
	PRReaderHint  string
}

// WorkItemListResult is one page of ListWorkItems results with cached PRs and
// the host's gh reader state.
type WorkItemListResult struct {
	Items         []WorkItemSummary
	NextCursor    string
	PRReaderState WorkItemPRReaderState
	PRReaderHint  string
}

type (
	// WorkItem re-exports workitems.WorkItem for Host API transport mapping.
	WorkItem = workitems.WorkItem
	// WorkItemSummary re-exports workitems.WorkItemSummary for Host API transport mapping.
	WorkItemSummary = workitems.WorkItemSummary
	// WorkItemSnapshot re-exports workitems.Snapshot for Host API transport mapping.
	WorkItemSnapshot = workitems.Snapshot
	// WorkItemLink re-exports workitems.Link for Host API transport mapping.
	WorkItemLink = workitems.Link
	// WorkItemStep re-exports workitems.Step for Host API transport mapping.
	WorkItemStep = workitems.Step
	// WorkItemStepInput re-exports workitems.StepInput for Host API transport mapping.
	WorkItemStepInput = workitems.StepInput
	// WorkItemNote re-exports workitems.Note for Host API transport mapping.
	WorkItemNote = workitems.Note
	// WorkItemKind re-exports workitems.Kind for Host API transport mapping.
	WorkItemKind = workitems.Kind
	// WorkItemStatusCategory re-exports workitems.StatusCategory for Host API transport mapping.
	WorkItemStatusCategory = workitems.StatusCategory
	// WorkItemListView re-exports workitems.ListView for Host API transport mapping.
	WorkItemListView = workitems.ListView
	// WorkItemListFilter re-exports workitems.ListFilter for Host API transport mapping.
	WorkItemListFilter = workitems.ListFilter
	// WorkItemListPage re-exports workitems.ListPage for Host API transport mapping.
	WorkItemListPage = workitems.ListPage
	// WorkItemSnapshotSource re-exports workitems.SnapshotSource for Host API transport mapping.
	WorkItemSnapshotSource = workitems.SnapshotSource
	// WorkItemLinkTargetKind re-exports workitems.LinkTargetKind for Host API transport mapping.
	WorkItemLinkTargetKind = workitems.LinkTargetKind
	// WorkItemLinkSource re-exports workitems.LinkSource for Host API transport mapping.
	WorkItemLinkSource = workitems.LinkSource
	// WorkItemLinkState re-exports workitems.LinkState for Host API transport mapping.
	WorkItemLinkState = workitems.LinkState
	// WorkItemLinkInput re-exports workitems.LinkInput for Host API transport mapping.
	WorkItemLinkInput = workitems.LinkInput
	// WorkItemPullRequest re-exports workitems.PullRequest for Host API transport mapping.
	WorkItemPullRequest = workitems.PullRequest
	// WorkItemPRReaderState re-exports workitems.PRReaderState for Host API transport mapping.
	WorkItemPRReaderState = workitems.PRReaderState
	// WorkItemCombinedCI re-exports workitems.CombinedCI for Host API transport mapping.
	WorkItemCombinedCI = workitems.CombinedCI
)

// Work item kind, status, view, snapshot source, and link enum constants re-exported for hostapi.
const (
	WorkItemKindJira  = workitems.KindJira
	WorkItemKindLocal = workitems.KindLocal

	WorkItemStatusTodo       = workitems.StatusTodo
	WorkItemStatusInProgress = workitems.StatusInProgress
	WorkItemStatusDone       = workitems.StatusDone

	WorkItemViewAll  = workitems.ViewAll
	WorkItemViewMine = workitems.ViewMine

	WorkItemSourceOAuth      = workitems.SourceOAuth
	WorkItemSourceTranscript = workitems.SourceTranscript

	WorkItemTargetSession = workitems.TargetSession
	WorkItemTargetTeam    = workitems.TargetTeam
	WorkItemTargetBranch  = workitems.TargetBranch
	WorkItemTargetPR      = workitems.TargetPR

	WorkItemLinkSourcePrompt       = workitems.LinkSourcePrompt
	WorkItemLinkSourceMCPRead      = workitems.LinkSourceMCPRead
	WorkItemLinkSourceBranch       = workitems.LinkSourceBranch
	WorkItemLinkSourcePR           = workitems.LinkSourcePR
	WorkItemLinkSourceMention      = workitems.LinkSourceMention
	WorkItemLinkSourceManual       = workitems.LinkSourceManual
	WorkItemLinkSourceTeamProposal = workitems.LinkSourceTeamProposal
	WorkItemLinkSourceTeamTask     = workitems.LinkSourceTeamTask

	WorkItemLinkStateLinked    = workitems.LinkStateLinked
	WorkItemLinkStateSuggested = workitems.LinkStateSuggested
	WorkItemLinkStateDismissed = workitems.LinkStateDismissed

	WorkItemPRReaderStateOK          = workitems.PRReaderStateOK
	WorkItemPRReaderStateGHMissing   = workitems.PRReaderStateGHMissing
	WorkItemPRReaderStateGHLoggedOut = workitems.PRReaderStateGHLoggedOut

	WorkItemCombinedCINone    = workitems.CombinedCINone
	WorkItemCombinedCISuccess = workitems.CombinedCISuccess
	WorkItemCombinedCIPending = workitems.CombinedCIPending
	WorkItemCombinedCIFailure = workitems.CombinedCIFailure
)
