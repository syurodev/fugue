package hostapi

import (
	"context"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	apiclientv1 "github.com/syurodev/fugue/pkg/pb/fugue/apiclient/v1"
)

func (h *apiClientHandler) ListHistory(ctx context.Context, req *connect.Request[apiclientv1.ListHistoryRequest]) (*connect.Response[apiclientv1.ListHistoryResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APIHistoryListing, error) {
		return svc.ListHistory(ctx, principal, req.Msg.GetWorkspaceId(), int(req.Msg.GetLimit()), int(req.Msg.GetOffset()))
	}, func(l app.APIHistoryListing) *apiclientv1.ListHistoryResponse {
		entries := make([]*apiclientv1.ApiHistorySummary, 0, len(l.Entries))
		for i := range l.Entries {
			entries = append(entries, protoAPIHistorySummary(&l.Entries[i]))
		}
		return &apiclientv1.ListHistoryResponse{
			Entries: entries,
			HasMore: l.HasMore,
		}
	})
}

func (h *apiClientHandler) GetHistoryEntry(ctx context.Context, req *connect.Request[apiclientv1.GetHistoryEntryRequest]) (*connect.Response[apiclientv1.GetHistoryEntryResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APIHistoryEntry, error) {
		return svc.GetHistoryEntry(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetHistoryId())
	}, func(entry app.APIHistoryEntry) *apiclientv1.GetHistoryEntryResponse {
		return &apiclientv1.GetHistoryEntryResponse{
			Entry: protoAPIHistoryEntry(&entry),
		}
	})
}

func (h *apiClientHandler) ClearHistory(ctx context.Context, req *connect.Request[apiclientv1.ClearHistoryRequest]) (*connect.Response[apiclientv1.ClearHistoryResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (int64, error) {
		return svc.ClearHistory(ctx, principal, req.Msg.GetWorkspaceId())
	}, func(deleted int64) *apiclientv1.ClearHistoryResponse {
		return &apiclientv1.ClearHistoryResponse{Deleted: deleted}
	})
}

func (h *apiClientHandler) ParseCurl(ctx context.Context, req *connect.Request[apiclientv1.ParseCurlRequest]) (*connect.Response[apiclientv1.ParseCurlResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APIParseCurlResult, error) {
		return svc.ParseCurl(principal, req.Msg.GetCommand())
	}, func(res app.APIParseCurlResult) *apiclientv1.ParseCurlResponse {
		return protoAPIParseCurlResponse(&res)
	})
}

func (h *apiClientHandler) ExportCurl(ctx context.Context, req *connect.Request[apiclientv1.ExportCurlRequest]) (*connect.Response[apiclientv1.ExportCurlResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) (app.APIExportCurlResult, error) {
		var inline *app.APIRequest
		if req.Msg.GetInlineRequest() != nil {
			parsed := apiRequestFromProto(req.Msg.GetInlineRequest())
			inline = &parsed
		}
		return svc.ExportCurl(ctx, principal, req.Msg.GetWorkspaceId(), req.Msg.GetRootName(), req.Msg.GetPath(), inline, req.Msg.GetEnvironmentName())
	}, func(res app.APIExportCurlResult) *apiclientv1.ExportCurlResponse {
		return &apiclientv1.ExportCurlResponse{
			Command:         res.Command,
			SecretVariables: res.SecretVariables,
		}
	})
}

func (h *apiClientHandler) ListProtocols(ctx context.Context, _ *connect.Request[apiclientv1.ListProtocolsRequest]) (*connect.Response[apiclientv1.ListProtocolsResponse], error) {
	return apiUnary(ctx, h, func(principal string, svc *app.APIClientService) ([]app.APIProtocolInfo, error) {
		return svc.ListProtocols(principal)
	}, func(list []app.APIProtocolInfo) *apiclientv1.ListProtocolsResponse {
		out := make([]*apiclientv1.ApiProtocolInfo, 0, len(list))
		for i := range list {
			out = append(out, protoAPIProtocolInfo(&list[i]))
		}
		return &apiclientv1.ListProtocolsResponse{Protocols: out}
	})
}
