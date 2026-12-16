package appstate

import (
	"testing"
)

func TestAPIActiveEnvironmentRoundTrip(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	store := newStoreFixture(t)

	got, err := store.GetAPIActiveEnvironment(ctx, "ws-1")
	if err != nil || got != "" {
		t.Fatalf("initial active env = (%q, %v), want empty", got, err)
	}
	if setErr := store.SetAPIActiveEnvironment(ctx, "ws-1", "dev", testNow()); setErr != nil {
		t.Fatalf("set dev: %v", setErr)
	}
	got, err = store.GetAPIActiveEnvironment(ctx, "ws-1")
	if err != nil || got != "dev" {
		t.Fatalf("after set dev = (%q, %v)", got, err)
	}
	if setErr := store.SetAPIActiveEnvironment(ctx, "ws-1", "stg", testNow()); setErr != nil {
		t.Fatalf("set stg: %v", setErr)
	}
	got, err = store.GetAPIActiveEnvironment(ctx, "ws-1")
	if err != nil || got != "stg" {
		t.Fatalf("after set stg = (%q, %v)", got, err)
	}
	if setErr := store.SetAPIActiveEnvironment(ctx, "ws-1", "", testNow()); setErr != nil {
		t.Fatalf("clear: %v", setErr)
	}
	got, err = store.GetAPIActiveEnvironment(ctx, "ws-1")
	if err != nil || got != "" {
		t.Fatalf("after clear = (%q, %v)", got, err)
	}
}

func TestAPIActiveEnvironmentClearIf(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	store := newStoreFixture(t)
	if err := store.SetAPIActiveEnvironment(ctx, "ws-1", "prod", testNow()); err != nil {
		t.Fatalf("set prod: %v", err)
	}
	if err := store.ClearAPIActiveEnvironmentIf(ctx, "ws-1", "staging"); err != nil {
		t.Fatalf("clear mismatch: %v", err)
	}
	got, err := store.GetAPIActiveEnvironment(ctx, "ws-1")
	if err != nil || got != "prod" {
		t.Fatalf("mismatch must keep prod, got (%q, %v)", got, err)
	}
	if clearErr := store.ClearAPIActiveEnvironmentIf(ctx, "ws-1", "prod"); clearErr != nil {
		t.Fatalf("clear match: %v", clearErr)
	}
	got, err = store.GetAPIActiveEnvironment(ctx, "ws-1")
	if err != nil || got != "" {
		t.Fatalf("match must clear, got (%q, %v)", got, err)
	}
}

func TestAPISecretBindingsApprovalAndScope(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	store := newStoreFixture(t)

	assertApproved := func(root, env, ref, scope string, want bool) {
		t.Helper()
		ok, err := store.IsAPISecretBindingApproved(ctx, "ws-1", root, env, "api_token", ref, scope)
		if err != nil || ok != want {
			t.Fatalf("approved(%s,%s,%s,%s) = (%v, %v), want %v", root, env, ref, scope, ok, err, want)
		}
	}
	assertApproved("root-a", "dev", "tok_dev", "workspace", false)
	b := &APISecretBinding{
		WorkspaceID:     "ws-1",
		RootName:        "root-a",
		EnvironmentName: "dev",
		VariableName:    "api_token",
		SecretRef:       "tok_dev",
		SecretScope:     "workspace",
	}
	if appErr := store.ApproveAPISecretBinding(ctx, b, testNow()); appErr != nil {
		t.Fatalf("approve: %v", appErr)
	}
	assertApproved("root-a", "dev", "tok_dev", "workspace", true)
	assertApproved("root-b", "dev", "tok_dev", "workspace", false)
	assertApproved("root-a", "prod", "tok_dev", "workspace", false)
	assertApproved("root-a", "dev", "tok_other", "workspace", false)
	assertApproved("root-a", "dev", "tok_dev", "global", false)
	list, listErr := store.ListAPISecretBindings(ctx, "ws-1", "root-a", "dev")
	if listErr != nil || len(list) != 1 || list[0].SecretRef != "tok_dev" || list[0].RootName != "root-a" {
		t.Fatalf("list root-a/dev = (%+v, %v), want 1 entry for root-a/tok_dev", list, listErr)
	}
	listB, listBErr := store.ListAPISecretBindings(ctx, "ws-1", "root-b", "dev")
	if listBErr != nil || len(listB) != 0 {
		t.Fatalf("list root-b/dev = (%+v, %v), want empty", listB, listBErr)
	}
}
