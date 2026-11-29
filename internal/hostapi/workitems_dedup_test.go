package hostapi

import (
	"context"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1/workitemsv1connect"
)

const testWorkitemsSecretTitle = "Secret title"

func TestWorkitemsConcurrentCommandIDDedup(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	wiClient, _, vc := newWorkitemsRPCClient(t, v)
	ctx := t.Context()

	assertConcurrentCreateSingleItem(t, ctx, wsID, wiClient)
	assertRetryAfterCreateFailure(t, ctx, wsID, wiClient, vc)
}

func assertConcurrentCreateSingleItem(
	t *testing.T,
	ctx context.Context,
	wsID string,
	wiClient workitemsv1connect.WorkItemServiceClient,
) {
	t.Helper()
	type createResult struct {
		item *workitemsv1.WorkItem
		err  error
	}
	resCh := make(chan createResult, 2)
	startGate := make(chan struct{})

	for range 2 {
		task := supervise.Go(ctx, "test.workitems.concurrent-create", func(callCtx context.Context) error {
			<-startGate
			resp, err := wiClient.CreateLocalWorkItem(callCtx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
				CommandId:   "cmd-concurrent-1",
				WorkspaceId: wsID,
				Title:       "Concurrent item",
			}))
			var item *workitemsv1.WorkItem
			if resp != nil {
				item = resp.Msg.GetItem()
			}
			resCh <- createResult{item: item, err: err}
			return nil
		})
		t.Cleanup(func() {
			if wErr := task.Wait(); wErr != nil {
				t.Errorf("wait concurrent create task: %v", wErr)
			}
		})
	}
	close(startGate)

	r1, r2 := <-resCh, <-resCh
	if r1.err != nil || r2.err != nil {
		t.Fatalf("concurrent creates failed: r1=%v r2=%v", r1.err, r2.err)
	}
	if r1.item.GetItemId() != r2.item.GetItemId() || r1.item.GetKey() != r2.item.GetKey() {
		t.Fatalf("concurrent creates produced different items: (%q, %q) vs (%q, %q)",
			r1.item.GetItemId(), r1.item.GetKey(), r2.item.GetItemId(), r2.item.GetKey())
	}

	listed, err := wiClient.ListWorkItems(ctx, connect.NewRequest(&workitemsv1.ListWorkItemsRequest{WorkspaceId: wsID}))
	if err != nil || len(listed.Msg.GetItems()) != 1 {
		t.Fatalf("ListWorkItems = (%d items, %v), want 1", len(listed.Msg.GetItems()), err)
	}
}

func assertRetryAfterCreateFailure(
	t *testing.T,
	ctx context.Context,
	wsID string,
	wiClient workitemsv1connect.WorkItemServiceClient,
	vc interface {
		Lock(context.Context, *connect.Request[vaultv1.LockRequest]) (*connect.Response[vaultv1.LockResponse], error)
		Unlock(context.Context, *connect.Request[vaultv1.UnlockRequest]) (*connect.Response[vaultv1.UnlockResponse], error)
	},
) {
	t.Helper()
	if _, lockErr := vc.Lock(ctx, connect.NewRequest(&vaultv1.LockRequest{})); lockErr != nil {
		t.Fatalf("Lock: %v", lockErr)
	}
	_, failErr := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId:   "cmd-retry-after-fail",
		WorkspaceId: wsID,
		Title:       "Retry item",
	}))
	assertConnectCode(t, failErr, connect.CodeFailedPrecondition, errcode.FailedPrecondition)

	if _, unlockErr := vc.Unlock(ctx, connect.NewRequest(&vaultv1.UnlockRequest{
		Passphrase: []byte(cheapvault.MasterPassword),
	})); unlockErr != nil {
		t.Fatalf("Unlock: %v", unlockErr)
	}
	retried, retryErr := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId:   "cmd-retry-after-fail",
		WorkspaceId: wsID,
		Title:       "Retry item",
	}))
	if retryErr != nil || retried.Msg.GetItem().GetItemId() == "" {
		t.Fatalf("retry after failure = (%+v, %v)", retried, retryErr)
	}
}

func TestWorkitemsCommandIDReplayRespectsVaultLock(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	wiClient, _, vc := newWorkitemsRPCClient(t, v)
	ctx := t.Context()

	first, err := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId:   "cmd-locked-replay",
		WorkspaceId: wsID,
		Title:       testWorkitemsSecretTitle,
	}))
	if err != nil || first.Msg.GetItem().GetTitle() != testWorkitemsSecretTitle {
		t.Fatalf("initial CreateLocalWorkItem = (%+v, %v)", first, err)
	}

	if _, lockErr := vc.Lock(ctx, connect.NewRequest(&vaultv1.LockRequest{})); lockErr != nil {
		t.Fatalf("Lock: %v", lockErr)
	}

	replayed, err := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId:   "cmd-locked-replay",
		WorkspaceId: wsID,
		Title:       testWorkitemsSecretTitle,
	}))
	if err != nil {
		t.Fatalf("replay while locked: %v", err)
	}
	got := replayed.Msg.GetItem()
	if got.GetItemId() != first.Msg.GetItem().GetItemId() || got.GetKey() != first.Msg.GetItem().GetKey() {
		t.Fatalf("replay id/key mismatch: got (%q, %q), want (%q, %q)",
			got.GetItemId(), got.GetKey(), first.Msg.GetItem().GetItemId(), first.Msg.GetItem().GetKey())
	}
	if !got.GetVaultLocked() || got.GetTitle() != "" {
		t.Fatalf("replay while locked leaked sealed title: vault_locked=%v title_len=%d",
			got.GetVaultLocked(), len(got.GetTitle()))
	}
}
