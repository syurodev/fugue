package hostapi

import (
	"os"
	"path/filepath"
	"testing"
	"time"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
)

func writeFakePRRPCGH(t *testing.T) string {
	t.Helper()
	ghBin := filepath.Join(t.TempDir(), "gh")
	testutil.WriteExecutable(t, ghBin, []byte(`#!/bin/sh
set -eu
case "$*" in
  *"auth status"*) exit 0 ;;
  *"--search=PAY-1 in:title"*)
    printf '[{"number":55,"title":"PAY-1 rpc PR","url":"https://github.com/acme/web/pull/55","state":"OPEN","isDraft":false,"headRefName":"feat/PAY-1","reviewDecision":"APPROVED","statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"}],"updatedAt":"2026-11-29T10:00:00Z"}]'
    ;;
  *) printf '[]' ;;
esac
`))
	return ghBin
}

func TestWorkitemsRefreshRPC(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	ghBin := writeFakePRRPCGH(t)

	v := startVendorHostWith(t, true, func(deps *app.HostDeps, _ string) {
		deps.VendorHostEnv = append(os.Environ(), "HOME="+t.TempDir())
		deps.GHBinary = ghBin
		deps.GHTimeout = 5 * time.Second
	})
	writeFugueHomeConfig(t, v.fugueHome, "[tasks]\nkey_prefix = \"PAY\"\n")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	wiClient, _, _ := newWorkitemsRPCClient(t, v)

	created, err := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId:   "cmd-rpc-pr-1",
		WorkspaceId: wsID,
		Title:       "Wire PR RPC",
	}))
	if err != nil {
		t.Fatalf("CreateLocalWorkItem: %v", err)
	}
	itemID := created.Msg.GetItem().GetItemId()

	tooMany := make([]string, 201)
	for i := range tooMany {
		tooMany[i] = itemID
	}
	if _, tooErr := wiClient.RefreshWorkItems(ctx, connect.NewRequest(&workitemsv1.RefreshWorkItemsRequest{ItemIds: tooMany})); tooErr == nil {
		t.Fatal("RefreshWorkItems accepted >200 items")
	} else {
		assertConnectCode(t, tooErr, connect.CodeInvalidArgument, errcode.InvalidArgument)
	}

	refRes, err := wiClient.RefreshWorkItems(ctx, connect.NewRequest(&workitemsv1.RefreshWorkItemsRequest{ItemIds: []string{itemID}}))
	if err != nil {
		t.Fatalf("RefreshWorkItems: %v", err)
	}
	if len(refRes.Msg.GetScheduled()) != 1 || refRes.Msg.GetPrReaderState() != workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_OK {
		t.Fatalf("RefreshWorkItems = %+v", refRes.Msg)
	}

	testutil.Poll(t, "GetWorkItem PRs populated", func() bool {
		got, gErr := wiClient.GetWorkItem(ctx, connect.NewRequest(&workitemsv1.GetWorkItemRequest{ItemId: itemID}))
		return gErr == nil && len(got.Msg.GetItem().GetPullRequests()) == 1
	})

	listed, err := wiClient.ListWorkItems(ctx, connect.NewRequest(&workitemsv1.ListWorkItemsRequest{WorkspaceId: wsID}))
	if err != nil {
		t.Fatalf("ListWorkItems: %v", err)
	}
	if len(listed.Msg.GetItems()) != 1 || len(listed.Msg.GetItems()[0].GetPullRequests()) != 1 ||
		listed.Msg.GetItems()[0].GetPullRequests()[0].GetCombinedCi() != workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_SUCCESS {
		t.Fatalf("ListWorkItems PRs = %+v", listed.Msg)
	}
}
