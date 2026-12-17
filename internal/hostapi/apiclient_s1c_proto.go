package hostapi

import (
	"github.com/syurodev/fugue/internal/app"
	apiclientv1 "github.com/syurodev/fugue/pkg/pb/fugue/apiclient/v1"
)

func protoAPIHistorySummary(s *app.APIHistorySummary) *apiclientv1.ApiHistorySummary {
	if s == nil {
		return nil
	}
	return &apiclientv1.ApiHistorySummary{
		HistoryId:     s.HistoryID,
		WorkspaceId:   s.WorkspaceID,
		RequestId:     s.RequestID,
		RequestName:   s.RequestName,
		Protocol:      s.Protocol,
		Method:        s.Method,
		DisplayUrl:    s.DisplayURL,
		EnvName:       s.EnvName,
		EnvLabel:      s.EnvLabel,
		StatusCode:    safeInt32(s.StatusCode),
		Outcome:       s.Outcome,
		StartedAtMs:   s.StartedAt.UnixMilli(),
		DurationMs:    s.DurationMs,
		BytesSent:     s.BytesSent,
		BytesReceived: s.BytesReceived,
		DetailsSealed: s.DetailsSealed,
		RequestPath:   s.RequestPath,
		ErrorCode:     s.ErrorCode,
	}
}

func protoAPIHistoryEntry(e *app.APIHistoryEntry) *apiclientv1.ApiHistoryEntry {
	if e == nil {
		return nil
	}
	return &apiclientv1.ApiHistoryEntry{
		Summary:               protoAPIHistorySummary(&e.Summary),
		RequestPath:           e.RequestPath,
		Request:               protoAPIRequest(&e.Request),
		StatusText:            e.StatusText,
		RequestHeaders:        protoAPIKVs(e.RequestHeaders),
		ResponseHeaders:       protoAPIKVs(e.ResponseHeaders),
		ResponseBody:          e.ResponseBody,
		ResponseBodyTruncated: e.ResponseBodyTruncated,
		Timings:               protoAPITimings(e.Timings),
		RedirectChain:         protoAPIRedirectChain(e.RedirectChain),
		ErrorCode:             e.ErrorCode,
		ErrorPhase:            e.ErrorPhase,
		ErrorMessage:          e.ErrorMessage,
		InsecureTls:           e.InsecureTLS,
		MetadataAddress:       e.MetadataAddress,
		SavedToFile:           e.SavedToFile,
		SavedPath:             e.SavedPath,
		RequestBodyTruncated:  e.RequestBodyTruncated,
	}
}

func protoAPIParseCurlResponse(res *app.APIParseCurlResult) *apiclientv1.ParseCurlResponse {
	if res == nil {
		return &apiclientv1.ParseCurlResponse{}
	}
	pending := make([]*apiclientv1.ApiPendingSecret, 0, len(res.PendingSecrets))
	for _, p := range res.PendingSecrets {
		pending = append(pending, &apiclientv1.ApiPendingSecret{
			VariableName: p.VariableName,
			Source:       p.Source,
		})
	}
	return &apiclientv1.ParseCurlResponse{
		Request:        protoAPIRequest(&res.Request),
		PendingSecrets: pending,
		DroppedFlags:   res.DroppedFlags,
		Warnings:       res.Warnings,
	}
}

func protoAPIProtocolInfo(p *app.APIProtocolInfo) *apiclientv1.ApiProtocolInfo {
	if p == nil {
		return nil
	}
	return &apiclientv1.ApiProtocolInfo{
		Id:          p.ID,
		DisplayName: p.DisplayName,
		Methods:     p.Methods,
		BodyKinds:   p.BodyKinds,
		AuthKinds:   p.AuthKinds,
		Settings:    p.Settings,
		Capabilities: &apiclientv1.ApiProtocolCapabilities{
			SupportsQuery:     p.Capabilities.SupportsQuery,
			SupportsHeaders:   p.Capabilities.SupportsHeaders,
			SupportsBody:      p.Capabilities.SupportsBody,
			SupportsAuth:      p.Capabilities.SupportsAuth,
			SupportsCookies:   p.Capabilities.SupportsCookies,
			SupportsRedirects: p.Capabilities.SupportsRedirects,
			SupportsTls:       p.Capabilities.SupportsTLS,
			SupportsStreaming: p.Capabilities.SupportsStreaming,
		},
	}
}
