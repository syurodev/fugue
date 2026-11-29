package client

import (
	"context"
	"fmt"
	"time"

	"connectrpc.com/connect"

	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1/workitemsv1connect"
)

// PR reader states and combined CI values mirrored from fugue.workitems.v1.
const (
	WorkItemPRReaderStateOK          = "ok"
	WorkItemPRReaderStateGHMissing   = "gh_missing"
	WorkItemPRReaderStateGHLoggedOut = "gh_logged_out"

	WorkItemCombinedCINone    = "none"
	WorkItemCombinedCISuccess = "success"
	WorkItemCombinedCIPending = "pending"
	WorkItemCombinedCIFailure = "failure"
)

// WorkItemPullRequest holds cached GitHub PR metadata and combined CI status.
type WorkItemPullRequest struct {
	Repo           string
	Number         int32
	URL            string
	Title          string
	State          string
	Draft          bool
	ReviewDecision string
	CombinedCI     string
	UpdatedAt      time.Time
}

// RefreshWorkItemsResult reports which items were scheduled for background PR
// refresh and which were skipped as fresh.
type RefreshWorkItemsResult struct {
	Scheduled     []string
	SkippedFresh  []string
	PRReaderState string
	PRReaderHint  string
}

// RefreshWorkItems schedules background PR/CI refreshes for up to 200 items,
// throttled to at most once per 60s per item.
func (c *Client) RefreshWorkItems(ctx context.Context, itemIDs []string) (RefreshWorkItemsResult, error) {
	res, err := workitemsv1connect.NewWorkItemServiceClient(c.hc, c.base).RefreshWorkItems(ctx,
		connect.NewRequest(&workitemsv1.RefreshWorkItemsRequest{
			ItemIds: itemIDs,
		}))
	if err != nil {
		return RefreshWorkItemsResult{}, fmt.Errorf("refresh work items: %w", err)
	}
	return RefreshWorkItemsResult{
		Scheduled:     res.Msg.GetScheduled(),
		SkippedFresh:  res.Msg.GetSkippedFresh(),
		PRReaderState: workItemPRReaderStateFromProto(res.Msg.GetPrReaderState()),
		PRReaderHint:  res.Msg.GetPrReaderHint(),
	}, nil
}
