package main

import (
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/credentials"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vault"
)

// The test below runs the Go and the Rust secret store (FUG-640) over one
// database, through the secretstore_probe example of core/crates/secretstore.

// secretsClock is the Go side's time; no row is compared by it.
func secretsClock() clock.Clock { return clock.NewFake(time.Date(2026, 12, 25, 8, 0, 0, 0, time.UTC)) }

// unlockedGo is the Go vault over store, unlocked.
func unlockedGo(t *testing.T, store *storage.Store) *vault.Service {
	t.Helper()
	service := goVault(t, store)
	cheapvault.Unlock(t, service)
	return service
}

func goStoreWithKeyring(t *testing.T, dataDir string) *storage.Store {
	t.Helper()
	store := openGoStore(t, dataDir)
	cheapvault.Save(t, vault.NewSQLKeyringStore(store.DB()))
	return store
}

func unlockedProbe(t *testing.T, bin, dataDir string) *storageProbe {
	t.Helper()
	probe := startStorageProbe(t, bin, dataDir)
	probe.run(t, "unlock "+cheapvault.MasterPassword)
	return probe
}

func TestRustAndGoOpenEachOthersSecrets(t *testing.T) {
	t.Parallel()
	bin, dataDir := coreBinary(t, "examples", "secretstore_probe"), filepath.Join(t.TempDir(), "Fugue")

	first := goStoreWithKeyring(t, dataDir)
	goSecrets := secretstore.New(first.DB(), unlockedGo(t, first), secretsClock(), ids.NewSequence("go-secret-"))
	if _, _, err := goSecrets.PutSecret(t.Context(), "global", "", "from-go", "", []byte("go-value-123")); err != nil {
		t.Fatalf("PutSecret: %v", err)
	}
	closeGoStore(t, first)

	probe := unlockedProbe(t, bin, dataDir)
	if got := probe.run(t, "secrets"); !slices.Equal(got, []string{"secret from-go go-value-123", "known 1"}) {
		t.Fatalf("the Rust store read %d rows of the Go store", len(got))
	}
	put := probe.run(t, "put rust-secret rust-value-456")
	if len(put) != 1 || !strings.HasSuffix(put[0], " 2") {
		t.Fatalf("the Rust put answered %q", put)
	}
	probe.close(t)

	checkRustSecrets(t, dataDir)
}

// checkRustSecrets reads with the Go store what the Rust store wrote.
func checkRustSecrets(t *testing.T, dataDir string) {
	t.Helper()
	second := openGoStore(t, dataDir)
	goSecrets := secretstore.New(second.DB(), unlockedGo(t, second), secretsClock(), ids.NewSequence("go-secret-b"))
	metas, err := goSecrets.ListSecrets(t.Context(), "", "")
	if err != nil || len(metas) != 2 || metas[1].Name != "rust-secret" || metas[1].Description != "from rust" {
		t.Fatalf("Go list = %+v, %v", metas, err)
	}
	opened, err := goSecrets.OpenSecretValue(t.Context(), metas[1].SecretID)
	if err != nil || string(opened) != "rust-value-456" {
		t.Fatalf("Go did not open the Rust secret: %v", err)
	}
	changes, err := goSecrets.ChangesSince(t.Context(), 0)
	if err != nil || len(changes) != 2 || changes[1].Name != "rust-secret" || changes[1].Kind != "secret_put" {
		t.Fatalf("Go journal = %+v, %v", changes, err)
	}
}

func TestRustAndGoOpenEachOthersAccounts(t *testing.T) {
	t.Parallel()
	bin, dataDir := coreBinary(t, "examples", "credentials_probe"), filepath.Join(t.TempDir(), "Fugue")

	first := goStoreWithKeyring(t, dataDir)
	book := credentials.NewBook(first.DB(), unlockedGo(t, first), secretsClock(), ids.NewSequence("go-account-"))
	account, err := book.AddAPIKey(t.Context(), credentials.ProviderAnthropic, "go-key", redact.NewSecret("sk-go"))
	if err != nil {
		t.Fatalf("AddAPIKey: %v", err)
	}
	if err = book.SaveUsage(t.Context(), account.ID, []credentials.LimitWindow{{Label: "Weekly", UsedPercent: 40, ResetsAt: 500}}); err != nil {
		t.Fatalf("SaveUsage: %v", err)
	}
	_, err = book.AddChatGPT(t.Context(), "go-plan", &credentials.ChatGPTTokens{
		ClientID: "client", Access: redact.NewSecret("go-access"), Refresh: redact.NewSecret("go-<refresh>&"),
	})
	if err != nil {
		t.Fatalf("AddChatGPT: %v", err)
	}
	closeGoStore(t, first)

	probe := unlockedProbe(t, bin, dataDir)
	want := []string{"account anthropic go-key sk-go Weekly=40", "account openai go-plan go-<refresh>&"}
	if got := probe.run(t, "accounts"); !slices.Equal(got, want) {
		t.Fatalf("the Rust book read the Go accounts differently (%d rows)", len(got))
	}
	probe.run(t, "add rust-key sk-rust")
	probe.run(t, "add-chatgpt rust-plan rust-refresh")
	probe.run(t, "usage rust-key 70")
	probe.close(t)

	second := openGoStore(t, dataDir)
	book = credentials.NewBook(second.DB(), unlockedGo(t, second), secretsClock(), ids.NewSequence("go-account-b"))
	checkRustAccounts(t, book)
}

func checkRustAccounts(t *testing.T, book *credentials.Book) {
	t.Helper()
	accounts, err := book.List(t.Context())
	if err != nil || len(accounts) != 4 {
		t.Fatalf("Go list = %d accounts, %v", len(accounts), err)
	}
	for i := range accounts {
		switch a := &accounts[i]; a.Label {
		case "rust-key":
			key, err := book.APIKey(t.Context(), a.ID)
			if err != nil || key.Reveal() != "sk-rust" || len(a.Usage) != 1 || a.Usage[0].UsedPercent != 70 || a.ObservedAt.IsZero() {
				t.Fatalf("Go read the Rust key account wrong: %v", err)
			}
		case "rust-plan":
			checkRustPlan(t, book, a.ID)
		}
	}
}

func checkRustPlan(t *testing.T, book *credentials.Book, id string) {
	t.Helper()
	tokens, err := book.ChatGPTTokens(t.Context(), id)
	if err != nil || tokens.Refresh.Reveal() != "rust-refresh" || tokens.ExpiresAt.Unix() != 1_800_000_000 || len(tokens.Scopes) != 1 {
		t.Fatalf("Go read the Rust plan account wrong: %v", err)
	}
}
