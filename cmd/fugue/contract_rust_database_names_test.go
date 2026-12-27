package main

import (
	"context"
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/database"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/database/v1/databasev1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
)

// What follows the connection's id in the names of its password record.
const firstName, secondName = ".password", ".password.2"

// fugue-hostd writes a replaced password under a second record name and the Go
// host writes over the first one (docs/ports.md). Each follows the record the
// other left.
func TestRustContractDatabasePasswordNamesFollowAcrossHosts(t *testing.T) {
	t.Parallel()
	coreBinary(t, "fugue-hostd")
	s := newScratch(t, probeRustHost, "")
	closeGoStore(t, goStoreWithKeyring(t, s.dataDir))

	var id string
	onRustDatabase(t, s, func(client databasev1connect.DatabaseServiceClient) {
		saved := savePassword(t, client, databaseDraft("names"), "first-password")
		id = saved.GetId()
		savePassword(t, client, saved, "second-password")
	})
	requirePasswordRecords(t, s.dataDir, map[string]string{secondName: "second-password"})

	goSavesPassword(t, s.dataDir, id, "go-password")
	requirePasswordRecords(t, s.dataDir, map[string]string{firstName: "go-password", secondName: "second-password"})

	// It has to read that the record names the Go host's name again: it then
	// writes the second one, over what was left, and drops the Go host's.
	onRustDatabase(t, s, func(client databasev1connect.DatabaseServiceClient) {
		got, err := client.GetConnection(t.Context(), connect.NewRequest(&databasev1.GetConnectionRequest{Id: id}))
		if err != nil || !got.Msg.GetConnection().GetHasPassword() {
			t.Fatalf("GetConnection after the Go host's save: %v", err)
		}
		savePassword(t, client, got.Msg.GetConnection(), "third-password")
	})
	requirePasswordRecords(t, s.dataDir, map[string]string{secondName: "third-password"})
}

// onRustDatabase runs use against a fugue-hostd on s with an unlocked vault,
// and stops the host.
func onRustDatabase(t *testing.T, s scratch, use func(databasev1connect.DatabaseServiceClient)) {
	t.Helper()
	p := spawnHost(t, probeRustHost, s)
	hc := joinHost(t, awaitServing(t, p, s.dataDir).SocketPath, hostv1.ClientKind_CLIENT_KIND_APP)
	unlock := connect.NewRequest(unlockWith(cheapvault.MasterPassword))
	if _, err := vaultv1connect.NewVaultServiceClient(hc, probeBaseURL).Unlock(t.Context(), unlock); err != nil {
		t.Fatalf("unlock: %v", err)
	}
	use(databasev1connect.NewDatabaseServiceClient(hc, probeBaseURL))
	stopHost(t, p)
}

func savePassword(
	t *testing.T, client databasev1connect.DatabaseServiceClient, c *databasev1.DbConnection, password string,
) *databasev1.DbConnection {
	t.Helper()
	req := &databasev1.SaveConnectionRequest{Connection: c, Password: []byte(password)}
	saved, err := client.SaveConnection(t.Context(), connect.NewRequest(req))
	if err != nil {
		t.Fatalf("SaveConnection: %v", err)
	}
	return saved.Msg.GetConnection()
}

// goSavesPassword gives the connection id a new password with the Go module.
func goSavesPassword(t *testing.T, dataDir, id, password string) {
	t.Helper()
	store := openGoStore(t, dataDir)
	defer closeGoStore(t, store)
	vaultService := unlockedGo(t, store)
	module, err := database.New(&database.Options{
		DB: store.DB(), Vault: vaultService, Clock: secretsClock(), IDs: ids.NewSequence("names-conn"),
		Secrets: databaseSeedSecrets{secretstore.New(store.DB(), vaultService, secretsClock(), ids.NewSequence("names-go-secret"))},
		Go: func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		},
	})
	if err != nil {
		t.Fatalf("database.New: %v", err)
	}
	defer module.Close()
	c, err := module.Get(t.Context(), id, "")
	if err != nil {
		t.Fatalf("Get: %v", err)
	}
	in := &database.SaveInput{Config: c}
	in.Secrets.Password = redact.NewSecret(password)
	if _, err := module.Save(t.Context(), in); err != nil {
		t.Fatalf("Save: %v", err)
	}
}

// requirePasswordRecords requires the secret records to be exactly want: what
// follows the connection's id in the name, and the value.
func requirePasswordRecords(t *testing.T, dataDir string, want map[string]string) {
	t.Helper()
	store := openGoStore(t, dataDir)
	defer closeGoStore(t, store)
	secrets := databaseSeedSecrets{secretstore.New(store.DB(), unlockedGo(t, store), secretsClock(), ids.NewSequence("names-view"))}
	records := storedRows(t, dataDir)["secret_records"]
	if len(records) != len(want) {
		t.Fatalf("%d secret records, want %d", len(records), len(want))
	}
	for _, row := range records {
		name := textColumn(t, row, columnName)
		at := strings.Index(name, firstName)
		if at < 0 {
			t.Fatalf("a secret record named %q", name)
		}
		value, err := secrets.ReadSecret(t.Context(), textColumn(t, row, "secret_id"))
		if err != nil || string(value) != want[name[at:]] {
			t.Fatalf("record %q does not hold what was given for it: %v", name[at:], err)
		}
	}
}
