package app

import (
	"context"

	"github.com/syurodev/fugue/internal/apiclient"
)

// ListHistory returns plain history metadata for workspaceID, newest first.
// It works while the vault is locked without opening sealed bodies.
func (s *APIClientService) ListHistory(ctx context.Context, principal, workspaceID string, limit, offset int) (APIHistoryListing, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return APIHistoryListing{}, err
	}
	out, err := s.svc.ListHistory(ctx, workspaceID, limit, offset)
	return out, apiErr("list API history", err)
}

// GetHistoryEntry unseals and returns a single history entry for workspaceID.
func (s *APIClientService) GetHistoryEntry(ctx context.Context, principal, workspaceID, historyID string) (APIHistoryEntry, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return APIHistoryEntry{}, err
	}
	out, err := s.svc.GetHistoryEntry(ctx, workspaceID, historyID)
	return out, apiErr("get API history entry", err)
}

// ClearHistory deletes all history entries for workspaceID and returns the count.
func (s *APIClientService) ClearHistory(ctx context.Context, principal, workspaceID string) (int64, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return 0, err
	}
	n, err := s.svc.ClearHistory(ctx, workspaceID)
	return n, apiErr("clear API history", err)
}

// ParseCurl parses a curl command string as plain data without executing a shell.
func (s *APIClientService) ParseCurl(principal, command string) (APIParseCurlResult, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return APIParseCurlResult{}, err
	}
	out, err := s.svc.ParseCurl(command)
	return out, apiErr("parse curl command", err)
}

// ExportCurl builds a curl command from a saved or inline request with secret
// variables rendered as $NAME placeholders.
func (s *APIClientService) ExportCurl(ctx context.Context, principal, workspaceID, rootName, relPath string, inlineReq *APIRequest, envName string) (APIExportCurlResult, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return APIExportCurlResult{}, err
	}
	out, err := s.svc.ExportCurl(ctx, workspaceID, rootName, relPath, inlineReq, envName)
	return out, apiErr("export curl command", err)
}

// ListProtocols returns the protocols supported by the API client engine.
func (s *APIClientService) ListProtocols(principal string) ([]APIProtocolInfo, error) {
	if err := requireAPIClientLocalPrincipal(principal); err != nil {
		return nil, err
	}
	return apiclient.ListProtocols(), nil
}
