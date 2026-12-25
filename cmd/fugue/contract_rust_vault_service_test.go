package main

import (
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vault"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
)

// VaultService: setup, status, unlock, recovery and lock, and the vault topic. The unlock backoff
// depends on the wall clock and is pinned by the tests of core/crates/vault.

func vaultCases() []contractCase {
	return []contractCase{
		{name: "the vault without a keyring", run: runVaultUnconfigured},
		{name: "the vault is unlocked and locked", seed: seedKeyring, run: runVaultUnlockLock},
		{name: "the vault is recovered with its key", seed: seedKeyring, run: runVaultRecovery},
		{name: "the vault is set up", run: runVaultSetup},
	}
}

// seedKeyring stores the cheap keyring, which cheapvault.MasterPassword opens.
func seedKeyring(t *testing.T, dataDir string) {
	t.Helper()
	db, err := storage.OpenDataDir(t.Context(), dataDir)
	if err != nil {
		t.Fatalf("open the database: %v", err)
	}
	defer func() {
		if closeErr := db.Close(); closeErr != nil {
			t.Errorf("close the database: %v", closeErr)
		}
	}()
	cheapvault.Save(t, vault.NewSQLKeyringStore(db))
}

func (h *contractHost) vaultClient() (*contractConn, vaultv1connect.VaultServiceClient) {
	h.t.Helper()
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	return conn, vaultv1connect.NewVaultServiceClient(conn.hc, probeBaseURL)
}

func unlockWith(passphrase string) *vaultv1.UnlockRequest {
	return &vaultv1.UnlockRequest{Passphrase: []byte(passphrase)}
}

func runVaultUnconfigured(h *contractHost) {
	unhelloed := vaultv1connect.NewVaultServiceClient(h.connect().hc, probeBaseURL)
	contractCall(h, "status before hello", unhelloed.GetStatus, &vaultv1.GetStatusRequest{})
	conn, client := h.vaultClient()
	events := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: "vault"})
	h.record("topic", events.next())
	contractCall(h, "status", client.GetStatus, &vaultv1.GetStatusRequest{})
	contractCall(h, "unlock", client.Unlock, unlockWith(cheapvault.MasterPassword))
	contractCall(h, "unlock with nothing", client.Unlock, unlockWith(""))
	contractCall(h, "lock", client.Lock, &vaultv1.LockRequest{})
}

func runVaultUnlockLock(h *contractHost) {
	conn, client := h.vaultClient()
	events := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: "vault"})
	h.record("topic", events.next())
	contractCall(h, "status", client.GetStatus, &vaultv1.GetStatusRequest{})
	contractCall(h, "a wrong passphrase", client.Unlock, unlockWith("not-the-password"))
	contractCall(h, "unlock with nothing", client.Unlock, unlockWith(""))
	contractCall(h, "unlock", client.Unlock, unlockWith(cheapvault.MasterPassword))
	h.record("unlocked event", events.next())
	contractCall(h, "lock", client.Lock, &vaultv1.LockRequest{})
	h.record("locked event", events.next())
	contractCall(h, "lock again", client.Lock, &vaultv1.LockRequest{})
}

func runVaultRecovery(h *contractHost) {
	_, client := h.vaultClient()
	recover := func(step, key string) {
		contractCall(h, step, client.UnlockWithRecovery, &vaultv1.UnlockWithRecoveryRequest{RecoveryKey: []byte(key)})
	}
	recover("a wrong key", "not-the-key")
	recover("no key", "")
	recover("the key", cheapvault.RecoveryKey)
	contractCall(h, "setup over a keyring", client.Setup, &vaultv1.SetupRequest{Passphrase: []byte(cheapvault.MasterPassword)})
}

// runVaultSetup records no successful setup: its answer holds a random recovery
// key. The Go and Rust keyrings are compared by contract_rust_vault_test.go and
// a setup through the Host API is checked here by its effect.
func runVaultSetup(h *contractHost) {
	_, client := h.vaultClient()
	setup := func(step, passphrase string) {
		contractCall(h, step, client.Setup, &vaultv1.SetupRequest{Passphrase: []byte(passphrase)})
	}
	setup("a short passphrase", "short")
	setup("no passphrase", "")
	res, err := client.Setup(h.context(), connect.NewRequest(&vaultv1.SetupRequest{Passphrase: []byte(cheapvault.MasterPassword)}))
	if err != nil || len(res.Msg.GetRecoveryKey()) == 0 {
		h.t.Fatalf("setup on the %s host: %v", h.kind, err)
	}
	// Without the recovery key, which is random.
	h.record("set up", answer(h.t, res.Msg.GetStatus()))
	contractCall(h, "lock", client.Lock, &vaultv1.LockRequest{})
	recovered, err := client.UnlockWithRecovery(h.context(),
		connect.NewRequest(&vaultv1.UnlockWithRecoveryRequest{RecoveryKey: res.Msg.GetRecoveryKey()}))
	if err != nil {
		h.t.Fatalf("the recovery key of the %s host did not unlock: %v", h.kind, err)
	}
	h.record("recovered", answer(h.t, recovered.Msg.GetStatus()))
	setup("again", cheapvault.MasterPassword)
}
