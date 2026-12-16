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
