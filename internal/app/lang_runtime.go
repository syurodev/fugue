package app

import "context"

// ListLanguageServers serves the ListLanguageServers Host API RPC (FUG-268).
func (rt *HostRuntime) ListLanguageServers(ctx context.Context, principal, workspaceID string) ([]LangServerView, error) {
	return rt.langs.List(ctx, principal, workspaceID)
}

// SetLanguageConsent serves the SetLanguageConsent Host API RPC (FUG-268).
func (rt *HostRuntime) SetLanguageConsent(ctx context.Context, principal, workspaceID string, allowed bool) error {
	return rt.langs.SetConsent(ctx, principal, workspaceID, allowed)
}

// SyncDocument serves the SyncDocument Host API RPC (FUG-268).
func (rt *HostRuntime) SyncDocument(ctx context.Context, principal string, ref LangDocRef, version int64, content string, closed bool) error {
	return rt.langs.Sync(ctx, principal, ref, version, content, closed)
}

// GoToDefinition serves the GoToDefinition Host API RPC (FUG-268).
func (rt *HostRuntime) GoToDefinition(ctx context.Context, principal string, ref LangDocRef, line, character int) ([]LangLocationView, error) {
	return rt.langs.Definition(ctx, principal, ref, line, character)
}
