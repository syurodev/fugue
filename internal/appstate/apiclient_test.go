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
