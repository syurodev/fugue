package main

import (
	"context"
	"slices"
	"strings"
	"testing"
	"time"

	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/database"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// runDatabaseKept leaves connections and their passwords behind, for the Go
// module to read once the host has stopped.
func runDatabaseKept(h *contractHost) {
	h.values.database = true
	_, vaultClient := h.vaultClient()
	client := h.databaseClient(hostv1.ClientKind_CLIENT_KIND_APP)
	contractCall(h, "unlock", vaultClient.Unlock, unlockWith(cheapvault.MasterPassword))
	save := func(step string, req *databasev1.SaveConnectionRequest) *databasev1.DbConnection {
		return answered(h, contractCall(h, step, client.SaveConnection, req)).GetConnection()
	}
	full := databaseDraft("kept")
	full.Database, full.Color, full.Comment, full.WarnBeforeProdWrites = "orders", "#a1B2c3", "two\nlines", proto.Bool(true)
	full.SchemaFilter, full.SensitiveColumns = []string{"public", "audit"}, []string{"*.token"}
	full.Ssl = &databasev1.DbSsl{Mode: databasev1.DbSslMode_DB_SSL_MODE_VERIFY_FULL, CertPath: "/c.pem", KeyPath: "/k.pem"}
	kept := save("save", &databasev1.SaveConnectionRequest{
		Connection: full, Password: []byte(databasePassword), KeyPassword: []byte(databasePassword),
	})
	again := databaseDraft("changed")
	// The endpoint stays: a password does not follow a connection elsewhere on
	// the Rust host (docs/ports.md).
	again.Id, again.Database = kept.GetId(), "reports"
	again.Ssl = full.GetSsl()
	save("change it, keeping the passwords", &databasev1.SaveConnectionRequest{Connection: again})
	save("replace a password", &databasev1.SaveConnectionRequest{Connection: again, Password: []byte(databasePassword)})
	asked := databaseDraft("asked")
	asked.SaveMode = databasev1.DbSaveMode_DB_SAVE_MODE_NEVER
	save("save one that asks", &databasev1.SaveConnectionRequest{Connection: asked, Password: []byte(databasePassword)})
	url := "postgres://app:" + databasePassword + "@db.example/shop"
	parsed := answered(h, contractCall(h, "parse", client.ParseConnectionURL, &databasev1.ParseConnectionURLRequest{Url: url}))
	save("save from a url", &databasev1.SaveConnectionRequest{Connection: databaseDraft("from url"), PendingId: parsed.GetPendingId()})
	contractCall(h, "duplicate", client.DuplicateConnection, &databasev1.DuplicateConnectionRequest{Id: kept.GetId()})
}

// goDatabaseView is what the Go module reads in dataDir: every connection, and
// for every stored password which connection it is named after and whether it
// is the one that was given.
func goDatabaseView(t *testing.T, dataDir string) any {
	t.Helper()
	store := openGoStore(t, dataDir)
	defer closeGoStore(t, store)
	vaultService := unlockedGo(t, store)
	secrets := databaseSeedSecrets{secretstore.New(store.DB(), vaultService, secretsClock(), ids.NewSequence("view-secret"))}
	module, err := database.New(&database.Options{
		DB: store.DB(), Vault: vaultService, Clock: secretsClock(), IDs: ids.NewSequence("view-conn"), Secrets: secrets,
		Go: func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		},
	})
	if err != nil {
		t.Fatalf("database.New: %v", err)
	}
	defer module.Close()
	listing, err := module.List(t.Context(), "")
	if err != nil || listing.DetailsWithheld {
		t.Fatalf("List: withheld %v, %v", listing.DetailsWithheld, err)
	}
	connections := make([]any, 0, len(listing.Connections))
	names := make([]string, 0, 2*len(listing.Connections))
	for i := range listing.Connections {
		c := listing.Connections[i]
		names = append(names, c.ID, c.Name)
		c.ID, c.CreatedAt, c.UpdatedAt = "", time.Time{}, time.Time{}
		connections = append(connections, c)
	}
	named := strings.NewReplacer(names...)
	records := storedRows(t, dataDir)["secret_records"]
	passwords := make([]string, 0, len(records))
	for _, row := range records {
		id, name := textColumn(t, row, "secret_id"), textColumn(t, row, columnName)
		value, err := secrets.ReadSecret(t.Context(), id)
		if err != nil {
			t.Fatalf("ReadSecret %s: %v", named.Replace(name), err)
		}
		verdict := " is not what was given"
		if string(value) == databasePassword {
			verdict = " is what was given"
		}
		// A replaced password is under a second name on the Rust host
		// (docs/ports.md); the Go module reads it by its id.
		passwords = append(passwords, strings.TrimSuffix(named.Replace(name), ".2")+verdict)
	}
	slices.Sort(passwords)
	// The changed one, the one that asks, the one from the URL and the copy;
	// two passwords of the first and one of the third.
	if len(connections) != 4 || len(passwords) != 3 {
		t.Fatalf("read %d connections and %d passwords, want 4 and 3", len(connections), len(passwords))
	}
	return decodedJSON(t, map[string]any{"connections": connections, "passwords": passwords})
}

func textColumn(t *testing.T, row map[string]any, column string) string {
	t.Helper()
	text, ok := row[column].(string)
	if !ok {
		t.Fatalf("column %s is %T", column, row[column])
	}
	return text
}
