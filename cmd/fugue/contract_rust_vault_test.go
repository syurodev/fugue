package main

import (
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vault"
)

// The tests below run the Go vault and the Rust vault (FUG-603) over one
// database, through the vault_probe example of core/crates/vault.

func buildVaultProbe(t *testing.T) string {
	t.Helper()
	return testutil.BuildCoreExample(t, filepath.Join("..", "..", "core"), "fugue-vault", "vault_probe", false)
}

func goVault(t *testing.T, store *storage.Store) *vault.Service {
	t.Helper()
	service, err := vault.NewService(t.Context(), vault.NewSQLKeyringStore(store.DB()), ids.NewSequence("vault-"))
	if err != nil {
		t.Fatalf("NewService: %v", err)
	}
	return service
}

func assertUnlocked(t *testing.T, probe *storageProbe, command string) {
	t.Helper()
	if got := probe.run(t, command); !slices.Equal(got, []string{"unlocked"}) {
		t.Fatal("the Rust vault did not unlock")
	}
}

func TestRustVaultUnlocksTheKeyringTheGoHostStored(t *testing.T) {
	t.Parallel()
	bin, dataDir := buildVaultProbe(t), filepath.Join(t.TempDir(), "Fugue")

	first := openGoStore(t, dataDir)
	cheapvault.Save(t, vault.NewSQLKeyringStore(first.DB()))
	closeGoStore(t, first)

	probe := startStorageProbe(t, bin, dataDir)
	probe.generation(t, 2)
	assertUnlocked(t, probe, "unlock "+cheapvault.MasterPassword)
	assertUnlocked(t, probe, "recover "+cheapvault.RecoveryKey)
	probe.close(t)
}

func TestRustVaultKeyringUnlocksInTheGoHost(t *testing.T) {
	t.Parallel()
	bin, dataDir := buildVaultProbe(t), filepath.Join(t.TempDir(), "Fugue")

	probe := startStorageProbe(t, bin, dataDir)
	probe.generation(t, 1)
	out := probe.run(t, "setup "+cheapvault.MasterPassword)
	probe.close(t)
	if len(out) == 0 {
		t.Fatal("the Rust setup printed no recovery key")
	}
	recovery, found := strings.CutPrefix(out[0], "recovery ")
	if !found {
		t.Fatal("the Rust setup printed no recovery key")
	}

	service := goVault(t, openGoStore(t, dataDir))
	if state := service.Snapshot().State; state != vault.StateLocked {
		t.Fatalf("Go vault over the Rust keyring is %s, want locked", state)
	}
	if err := service.Unlock(t.Context(), redact.NewSecret(cheapvault.MasterPassword)); err != nil {
		t.Fatalf("Unlock: %v", err)
	}
	service.Lock()
	if err := service.UnlockWithRecovery(t.Context(), redact.NewSecret(recovery)); err != nil {
		t.Fatalf("UnlockWithRecovery: %v", err)
	}
}
