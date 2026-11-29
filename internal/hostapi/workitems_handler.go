package hostapi

import (
	"context"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1/workitemsv1connect"
)

type workitemsHandler struct{ backend app.Backend }

type workitemsServiceProvider interface {
	WorkitemsService() (*app.WorkitemsService, error)
}

func (h *workitemsHandler) service(ctx context.Context) (string, *app.WorkitemsService, error) {
	principal, authErr := localSessionPrincipal(ctx, h.backend, "work items")
	if authErr != nil {
		return "", nil, authErr
	}
	provider, ok := h.backend.(workitemsServiceProvider)
	if !ok {
		return "", nil, toConnectError(ctx, h.backend, errcode.New(errcode.Unavailable, "the work items service is unavailable"))
	}
	svc, err := provider.WorkitemsService()
	if err != nil {
		return "", nil, toConnectError(ctx, h.backend, err)
	}
	return principal, svc, nil
}

func (h *workitemsHandler) ListWorkItems(
	ctx context.Context,
	req *connect.Request[workitemsv1.ListWorkItemsRequest],
) (*connect.Response[workitemsv1.ListWorkItemsResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	status, err := workItemStatusCategoryFromProto(req.Msg.GetStatusCategory(), true)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	view, err := workItemListViewFromProto(req.Msg.GetView())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	page, err := svc.ListWorkItems(ctx, principal, &app.WorkItemListFilter{
		WorkspaceID:     req.Msg.GetWorkspaceId(),
		StatusCategory:  status,
		IncludeArchived: req.Msg.GetIncludeArchived(),
		View:            view,
		Cursor:          req.Msg.GetCursor(),
		Limit:           int(req.Msg.GetLimit()),
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	items := make([]*workitemsv1.WorkItemSummary, 0, len(page.Items))
	for i := range page.Items {
		items = append(items, workItemSummaryToProto(&page.Items[i]))
	}
	return connect.NewResponse(&workitemsv1.ListWorkItemsResponse{
		Items:         items,
		NextCursor:    page.NextCursor,
		PrReaderState: workItemPRReaderStateToProto(page.PRReaderState),
		PrReaderHint:  page.PRReaderHint,
	}), nil
}

func (h *workitemsHandler) GetWorkItem(
	ctx context.Context,
	req *connect.Request[workitemsv1.GetWorkItemRequest],
) (*connect.Response[workitemsv1.GetWorkItemResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	detail, err := svc.GetWorkItem(ctx, principal, req.Msg.GetItemId())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&workitemsv1.GetWorkItemResponse{
		Item:          workItemDetailToProto(&detail),
		PrReaderState: workItemPRReaderStateToProto(detail.PRReaderState),
		PrReaderHint:  detail.PRReaderHint,
	}), nil
}

func (h *workitemsHandler) CreateLocalWorkItem(
	ctx context.Context,
	req *connect.Request[workitemsv1.CreateLocalWorkItemRequest],
) (*connect.Response[workitemsv1.CreateLocalWorkItemResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	status, err := workItemStatusCategoryFromProto(req.Msg.GetStatusCategory(), true)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	item, err := svc.CreateLocalWorkItem(ctx, &app.CreateLocalWorkItemCommand{
		Principal:      principal,
		CommandID:      req.Msg.GetCommandId(),
		WorkspaceID:    req.Msg.GetWorkspaceId(),
		Title:          req.Msg.GetTitle(),
		StatusCategory: status,
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&workitemsv1.CreateLocalWorkItemResponse{Item: workItemToProto(&item)}), nil
}

func (h *workitemsHandler) LinkWorkItem(
	ctx context.Context,
	req *connect.Request[workitemsv1.LinkWorkItemRequest],
) (*connect.Response[workitemsv1.LinkWorkItemResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	tk, err := workItemTargetKindFromProto(req.Msg.GetTargetKind())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	link, err := svc.LinkWorkItem(ctx, &app.LinkWorkItemCommand{
		Principal:   principal,
		WorkspaceID: req.Msg.GetWorkspaceId(),
		ItemID:      req.Msg.GetItemId(),
		Key:         req.Msg.GetKey(),
		URL:         req.Msg.GetUrl(),
		TargetKind:  tk,
		TargetRef:   req.Msg.GetTargetRef(),
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&workitemsv1.LinkWorkItemResponse{Link: workItemLinkToProto(&link)}), nil
}

func (h *workitemsHandler) DismissLink(
	ctx context.Context,
	req *connect.Request[workitemsv1.DismissLinkRequest],
) (*connect.Response[workitemsv1.DismissLinkResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	tk, err := workItemTargetKindFromProto(req.Msg.GetTargetKind())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	link, err := svc.DismissLink(ctx, principal, req.Msg.GetItemId(), tk, req.Msg.GetTargetRef())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&workitemsv1.DismissLinkResponse{Link: workItemLinkToProto(&link)}), nil
}

func (h *workitemsHandler) SetWorkItemRoots(
	ctx context.Context,
	req *connect.Request[workitemsv1.SetWorkItemRootsRequest],
) (*connect.Response[workitemsv1.SetWorkItemRootsResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	item, err := svc.SetWorkItemRoots(ctx, &app.SetWorkItemRootsCommand{
		Principal:        principal,
		ItemID:           req.Msg.GetItemId(),
		ExpectedRevision: req.Msg.GetExpectedRevision(),
		Roots:            workItemRootInputsFromProto(req.Msg.GetRoots()),
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&workitemsv1.SetWorkItemRootsResponse{Item: workItemToProto(&item)}), nil
}

func (h *workitemsHandler) UpdateSteps(
	ctx context.Context,
	req *connect.Request[workitemsv1.UpdateStepsRequest],
) (*connect.Response[workitemsv1.UpdateStepsResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	item, err := svc.UpdateSteps(
		ctx,
		principal,
		req.Msg.GetItemId(),
		req.Msg.GetExpectedRevision(),
		workItemStepInputsFromProto(req.Msg.GetSteps()),
	)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&workitemsv1.UpdateStepsResponse{Item: workItemToProto(&item)}), nil
}

func callWorkitemsRPC[T, Res any](
	ctx context.Context,
	h *workitemsHandler,
	fn func(ctx context.Context, principal string, svc *app.WorkitemsService) (T, error),
	wrap func(T) *Res,
) (*connect.Response[Res], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	val, err := fn(ctx, principal, svc)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(wrap(val)), nil
}

func (h *workitemsHandler) UpdateNote(
	ctx context.Context,
	req *connect.Request[workitemsv1.UpdateNoteRequest],
) (*connect.Response[workitemsv1.UpdateNoteResponse], error) {
	return callWorkitemsRPC(ctx, h,
		func(callCtx context.Context, principal string, svc *app.WorkitemsService) (app.WorkItemNote, error) {
			return svc.UpdateNote(callCtx, principal, req.Msg.GetItemId(), req.Msg.GetExpectedRevision(), req.Msg.GetMarkdown())
		},
		func(note app.WorkItemNote) *workitemsv1.UpdateNoteResponse {
			return &workitemsv1.UpdateNoteResponse{Note: workItemNoteToProto(&note)}
		},
	)
}

func (h *workitemsHandler) SetLocalStatus(
	ctx context.Context,
	req *connect.Request[workitemsv1.SetLocalStatusRequest],
) (*connect.Response[workitemsv1.SetLocalStatusResponse], error) {
	principal, svc, authErr := h.service(ctx)
	if authErr != nil {
		return nil, authErr
	}
	status, err := workItemStatusCategoryFromProto(req.Msg.GetStatusCategory(), false)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	item, err := svc.SetLocalStatus(ctx, principal, req.Msg.GetItemId(), req.Msg.GetExpectedRevision(), status)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&workitemsv1.SetLocalStatusResponse{Item: workItemToProto(&item)}), nil
}

func callWorkitemsStateRPC[Res any](
	ctx context.Context,
	h *workitemsHandler,
	itemID string,
	expectedRev uint64,
	op func(*app.WorkitemsService, context.Context, string, string, uint64) (app.WorkItem, error),
	wrap func(*workitemsv1.WorkItem) *Res,
) (*connect.Response[Res], error) {
	return callWorkitemsRPC(ctx, h,
		func(callCtx context.Context, principal string, svc *app.WorkitemsService) (app.WorkItem, error) {
			return op(svc, callCtx, principal, itemID, expectedRev)
		},
		func(item app.WorkItem) *Res { return wrap(workItemToProto(&item)) },
	)
}

func (h *workitemsHandler) ArchiveWorkItem(
	ctx context.Context,
	req *connect.Request[workitemsv1.ArchiveWorkItemRequest],
) (*connect.Response[workitemsv1.ArchiveWorkItemResponse], error) {
	return callWorkitemsStateRPC(ctx, h, req.Msg.GetItemId(), req.Msg.GetExpectedRevision(),
		(*app.WorkitemsService).ArchiveWorkItem,
		func(it *workitemsv1.WorkItem) *workitemsv1.ArchiveWorkItemResponse {
			return &workitemsv1.ArchiveWorkItemResponse{Item: it}
		},
	)
}

func (h *workitemsHandler) RestoreWorkItem(
	ctx context.Context,
	req *connect.Request[workitemsv1.RestoreWorkItemRequest],
) (*connect.Response[workitemsv1.RestoreWorkItemResponse], error) {
	return callWorkitemsStateRPC(ctx, h, req.Msg.GetItemId(), req.Msg.GetExpectedRevision(),
		(*app.WorkitemsService).RestoreWorkItem,
		func(it *workitemsv1.WorkItem) *workitemsv1.RestoreWorkItemResponse {
			return &workitemsv1.RestoreWorkItemResponse{Item: it}
		},
	)
}

func (h *workitemsHandler) RefreshWorkItems(
	ctx context.Context,
	req *connect.Request[workitemsv1.RefreshWorkItemsRequest],
) (*connect.Response[workitemsv1.RefreshWorkItemsResponse], error) {
	return callWorkitemsRPC(ctx, h,
		func(callCtx context.Context, principal string, svc *app.WorkitemsService) (app.RefreshWorkItemsResult, error) {
			return svc.RefreshWorkItems(callCtx, principal, req.Msg.GetItemIds())
		},
		func(res app.RefreshWorkItemsResult) *workitemsv1.RefreshWorkItemsResponse {
			return &workitemsv1.RefreshWorkItemsResponse{
				Scheduled:     res.Scheduled,
				SkippedFresh:  res.SkippedFresh,
				PrReaderState: workItemPRReaderStateToProto(res.PRReaderState),
				PrReaderHint:  res.PRReaderHint,
			}
		},
	)
}

var _ workitemsv1connect.WorkItemServiceHandler = (*workitemsHandler)(nil)
