package main

import (
	"testing"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/vault"
)

// goVault is the Go vault of a store, for the cross-host tests that seed one.

func goVault(t *testing.T, store *storage.Store) *vault.Service {
	t.Helper()
	service, err := vault.NewService(t.Context(), vault.NewSQLKeyringStore(store.DB()), ids.NewSequence("vault-"))
	if err != nil {
		t.Fatalf("NewService: %v", err)
	}
	return service
}
