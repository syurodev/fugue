package main

import (
	"context"
	"fmt"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/database"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/database/v1/databasev1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
)

// fugue.database.v1: the connections, connection URLs, provided passwords and
// history (FUG-672). Queries, schemas and exports are served by the Go host
// only, so no case calls them.

const (
	databaseWorkspace = "ws-1"
	databasePassword  = "contract-db-password"
	// The ids the seed makes, in the order of its saves.
	seededForever = "db-conn-1"
	seededNever   = "db-conn-2"
	seededLocal   = "db-conn-3"
	databaseUser  = "app"
	keyPendingID  = "pendingId"
	mysqlCAURL    = "mysql://u@10.0.0.5:3307/shop?ssl-mode=VERIFY_IDENTITY&ssl-ca=%2Fca.pem"
)

// mysqlCAGap is the one URL of the case the hosts read differently: `ssl-ca` is
// MySQL's own name of the CA file, which Go takes and drops.
func mysqlCAGap() []contractGap {
	answer := func(ssl string) string {
		return `{"message":{"connection":{"engine":"DB_ENGINE_MYSQL","host":"10.0.0.5","port":3307,"database":"shop","user":"u",` +
			`"ssl":` + ssl + `,"warnBeforeProdWrites":false,"prodLike":true,` +
			`"createdAt":"0001-01-01T00:00:00Z","updatedAt":"0001-01-01T00:00:00Z"}}}`
	}
	return []contractGap{{
		step:     "url " + mysqlCAURL,
		goWant:   answer(`{"mode":"DB_SSL_MODE_VERIFY_FULL"}`),
		rustWant: answer(`{"mode":"DB_SSL_MODE_VERIFY_FULL","caPath":"/ca.pem"}`),
	}}
}

func databaseCases() []contractCase {
	return []contractCase{
		{name: "database connections the Go module wrote are answered alike", seed: seedDatabase, run: runDatabaseReads},
		{name: "database connections are saved and refused alike", seed: seedKeyring, run: runDatabaseWrites, gaps: mysqlCAGap()},
		{
			name: "database connections either host wrote are read by the Go module", seed: seedKeyring,
			run: runDatabaseKept, stored: goDatabaseView, sealed: []string{"database_", "secret_"},
		},
	}
}

// databaseValue replaces the ids of connections and pending passwords, and the
// times of this run. The Go host answers a saved time as its clock read it and
// fugue-hostd as it stored it, so those are not numbered.
func (v *volatile) databaseValue(name, text string) (any, bool) {
	switch name {
	case "id":
		if text == "" {
			return nil, false
		}
		return v.ordinal("connection", text), true
	case keyPendingID:
		if text == "" {
			return nil, false
		}
		return v.ordinal("pending", text), true
	case keyCreatedAt, keyUpdatedAt:
		at, err := time.Parse(time.RFC3339Nano, text)
		return "<at>", err == nil && v.during(at)
	}
	return nil, false
}

func TestRustContractReplacesOnlyTheDatabaseValuesOfTheRun(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(testutil.OSClock().Now())
	values := volatile{since: clk.Now().Add(-time.Minute), database: true}
	now, old := clk.Now().UTC().Format(time.RFC3339Nano), "0001-01-01T00:00:00Z"
	got := encoded(values.normalise("", decoded(t, []any{
		map[string]any{"id": "a", keyPendingID: "p", keyCreatedAt: now, keyUpdatedAt: old},
		map[string]any{"id": "", keyPendingID: "", "name": "a"},
	})))
	want := `[{"createdAt":"<at>","id":"<connection:1>","pendingId":"<pending:1>","updatedAt":"0001-01-01T00:00:00Z"},` +
		`{"id":"","name":"a","pendingId":""}]`
	if got != canonical(want) {
		t.Fatalf("got %s\nwant %s", got, want)
	}
}

// databaseSeedSecrets is the secret store as the database module of the seed
// sees it.
type databaseSeedSecrets struct{ store *secretstore.Store }

func (s databaseSeedSecrets) PutSecret(ctx context.Context, scope database.Scope, name string, value []byte) (string, error) {
	meta, err := s.store.PutOwnedSecret(ctx, secretstore.OwnerDatabase, string(scope.Kind), scope.WorkspaceID, name, "Used by a database connection", value)
	if err != nil {
		return "", fmt.Errorf("put the secret: %w", err)
	}
	return meta.SecretID, nil
}

func (s databaseSeedSecrets) ReadSecret(ctx context.Context, id string) ([]byte, error) {
	value, err := s.store.OpenOwnedSecretValue(ctx, secretstore.OwnerDatabase, id)
	if err != nil {
		return nil, fmt.Errorf("open the secret: %w", err)
	}
	return value, nil
}

func (s databaseSeedSecrets) DeleteSecret(ctx context.Context, id string) error {
	if err := s.store.DeleteOwnedSecret(ctx, secretstore.OwnerDatabase, id); err != nil {
		return fmt.Errorf("delete the secret: %w", err)
	}
	return nil
}

// seedDatabase writes three connections with the Go module.
func seedDatabase(t *testing.T, dataDir string) {
	t.Helper()
	store := goStoreWithKeyring(t, dataDir)
	vaultService := unlockedGo(t, store)
	module, err := database.New(&database.Options{
		DB: store.DB(), Vault: vaultService, Clock: secretsClock(), IDs: ids.NewSequence("db-conn"),
		Secrets: databaseSeedSecrets{secretstore.New(store.DB(), vaultService, secretsClock(), ids.NewSequence("db-secret"))},
		Go: func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		},
	})
	if err != nil {
		t.Fatalf("database.New: %v", err)
	}
	global := database.Scope{Kind: database.ScopeGlobal}
	connections := []database.Connection{
		{
			Name: "shop <prod>", Engine: database.EnginePostgres, Host: "db.example", Database: "orders", User: databaseUser,
			Auth: database.AuthUserPassword, SaveMode: database.SaveForever, Scope: global, Comment: "two\nlines", EnvLabel: "prod",
			Color: "#a1B2c3", SchemaFilter: []string{"public"}, SensitiveColumns: []string{"*.token"},
		},
		{
			Name: "asked", Engine: database.EngineMySQL, Host: "127.0.0.1", User: "root", EnvLabel: "dev",
			Auth: database.AuthUserPassword, SaveMode: database.SaveNever, Scope: global,
		},
		{
			Name: "local", Engine: database.EnginePostgres, Host: "::1", User: databaseUser, WarnBeforeProdWrites: true, EnvLabel: "qa-1",
			Auth: database.AuthNone, SaveMode: database.SaveNever,
			Scope: database.Scope{Kind: database.ScopeWorkspace, WorkspaceID: databaseWorkspace},
		},
	}
	for i := range connections {
		c := &connections[i]
		in := &database.SaveInput{Config: *c}
		if c.SaveMode == database.SaveForever {
			in.Secrets.Password = redact.NewSecret(databasePassword)
		}
		if _, err := module.Save(t.Context(), in); err != nil {
			t.Fatalf("Save %s: %v", c.Name, err)
		}
	}
	module.Close()
	closeGoStore(t, store)
}

func (h *contractHost) databaseClient(kind hostv1.ClientKind) databasev1connect.DatabaseServiceClient {
	h.t.Helper()
	return databasev1connect.NewDatabaseServiceClient(h.join(kind).hc, probeBaseURL)
}

// runDatabaseReads changes no row: each host seeds its own, sealed with its own
// nonces.
func runDatabaseReads(h *contractHost) {
	h.values.database = true
	_, vaultClient := h.vaultClient()
	client := h.databaseClient(hostv1.ClientKind_CLIENT_KIND_APP)
	list := func(step, workspace string) {
		contractCall(h, step, client.ListConnections, &databasev1.ListConnectionsRequest{WorkspaceId: workspace})
	}
	get := func(step, id, workspace string) {
		contractCall(h, step, client.GetConnection, &databasev1.GetConnectionRequest{Id: id, WorkspaceId: workspace})
	}
	list("list while locked", databaseWorkspace)
	get("get while locked", seededForever, "")
	contractCall(h, "unlock", vaultClient.Unlock, unlockWith(cheapvault.MasterPassword))
	list(stepList, "")
	list("list a workspace", databaseWorkspace)
	get("get", seededForever, "")
	get("get another", seededNever, databaseWorkspace)
	get("get a local one", seededLocal, databaseWorkspace)
	get("get from outside its workspace", seededLocal, "")
	get("get what is not there", nothing, "")
	history := &databasev1.ListHistoryRequest{ConnectionId: seededForever}
	contractCall(h, "history", client.ListHistory, history)
	contractCall(h, "history of what is not there", client.ListHistory, &databasev1.ListHistoryRequest{ConnectionId: nothing})
	contractCall(h, "clear an empty history", client.ClearHistory, &databasev1.ClearHistoryRequest{ConnectionId: seededForever})
	provide := func(step, id, password string) {
		contractCall(h, step, client.ProvidePassword, &databasev1.ProvidePasswordRequest{Id: id, Password: []byte(password)})
	}
	provide("provide", seededNever, databasePassword)
	provide("provide nothing", seededNever, "")
	provide("provide for a stored one", seededForever, databasePassword)
	provide("provide for what is not there", nothing, databasePassword)
	contractCall(h, "lock", vaultClient.Lock, &vaultv1.LockRequest{})
	list("list again while locked", "")
}

func databaseDraft(name string) *databasev1.DbConnection {
	return &databasev1.DbConnection{
		Name: name, Engine: databasev1.DbEngine_DB_ENGINE_POSTGRES, Host: "db.example", User: databaseUser,
		Auth: databasev1.DbAuth_DB_AUTH_USER_PASSWORD, SaveMode: databasev1.DbSaveMode_DB_SAVE_MODE_FOREVER,
		ScopeKind: databasev1.DbScopeKind_DB_SCOPE_KIND_GLOBAL, EnvLabel: "uat",
	}
}

// runDatabaseWrites deletes what it saved at the end: a sealed value is random,
// so no row may remain to be compared.
func runDatabaseWrites(h *contractHost) {
	h.values.database = true
	unannounced := databasev1connect.NewDatabaseServiceClient(h.connect().hc, probeBaseURL)
	contractCall(h, "list before hello", unannounced.ListConnections, &databasev1.ListConnectionsRequest{})
	for _, kind := range []hostv1.ClientKind{
		hostv1.ClientKind_CLIENT_KIND_CLI, hostv1.ClientKind_CLIENT_KIND_TUI, hostv1.ClientKind_CLIENT_KIND_APP_BACKGROUND,
	} {
		other := h.databaseClient(kind)
		contractCall(h, kind.String()+" lists", other.ListConnections, &databasev1.ListConnectionsRequest{})
		contractCall(h, kind.String()+" saves nothing", other.SaveConnection, &databasev1.SaveConnectionRequest{})
		contractCall(h, kind.String()+" reads a url", other.ParseConnectionURL, &databasev1.ParseConnectionURLRequest{Url: "x"})
	}
	_, vaultClient := h.vaultClient()
	client := h.databaseClient(hostv1.ClientKind_CLIENT_KIND_APP)
	contractCall(h, "save while locked", client.SaveConnection, &databasev1.SaveConnectionRequest{Connection: databaseDraft("locked")})
	contractCall(h, "unlock", vaultClient.Unlock, unlockWith(cheapvault.MasterPassword))
	runDatabaseRefusals(h, client)
	runDatabaseLife(h, client)
}

func runDatabaseRefusals(h *contractHost, client databasev1connect.DatabaseServiceClient) {
	h.t.Helper()
	contractCall(h, "save nothing", client.SaveConnection, &databasev1.SaveConnectionRequest{})
	for _, tc := range []struct {
		step   string
		change func(*databasev1.DbConnection)
	}{
		{"no engine", func(c *databasev1.DbConnection) { c.Engine = 0 }},
		{"an unknown engine", func(c *databasev1.DbConnection) { c.Engine = 99 }},
		{"no auth", func(c *databasev1.DbConnection) { c.Auth = 0 }},
		{"an unknown save mode", func(c *databasev1.DbConnection) { c.SaveMode = 99 }},
		{"an unknown ssl mode", func(c *databasev1.DbConnection) { c.Ssl = &databasev1.DbSsl{Mode: 99} }},
		{"no scope", func(c *databasev1.DbConnection) { c.ScopeKind = 0 }},
		{"no environment label", func(c *databasev1.DbConnection) { c.EnvLabel = "" }},
		{"a port too far", func(c *databasev1.DbConnection) { c.Port = 70000 }},
		{"a host with a space", func(c *databasev1.DbConnection) { c.Host = "a b" }},
		{"an ssh configuration that is not there", func(c *databasev1.DbConnection) { c.SshConfigId = nothing }},
		{"an id that is not there", func(c *databasev1.DbConnection) { c.Id = nothing }},
	} {
		c := databaseDraft("refused")
		tc.change(c)
		contractCall(h, tc.step, client.SaveConnection, &databasev1.SaveConnectionRequest{Connection: c, Password: []byte(databasePassword)})
	}
	for _, url := range []string{
		"", "redis://h/x", "postgres://h h/x", "postgres://h:0/x", "mysql://[::1/x",
		"postgres://db.example", mysqlCAURL,
		"postgresql://db.example/x?user=u&sslmode=disable",
	} {
		contractCall(h, "url "+url, client.ParseConnectionURL, &databasev1.ParseConnectionURLRequest{Url: url})
	}
}

func runDatabaseLife(h *contractHost, client databasev1connect.DatabaseServiceClient) {
	h.t.Helper()
	save := func(step string, req *databasev1.SaveConnectionRequest) *databasev1.DbConnection {
		return contractCall(h, step, client.SaveConnection, req).GetConnection()
	}
	first := answered(h, contractCall(h, "save", client.SaveConnection,
		&databasev1.SaveConnectionRequest{Connection: databaseDraft("shop"), Password: []byte(databasePassword)})).GetConnection()
	save("save the same name", &databasev1.SaveConnectionRequest{Connection: databaseDraft("shop")})
	url := "postgres://app:" + databasePassword + "@db.example/shop"
	parse := func(step string) string {
		return contractCall(h, step, client.ParseConnectionURL, &databasev1.ParseConnectionURLRequest{Url: url}).GetPendingId()
	}
	moved := databaseDraft("moved")
	moved.Host = "attacker.example"
	save("a pending password elsewhere", &databasev1.SaveConnectionRequest{Connection: moved, PendingId: parse("parse")})
	pending := save("save a pending password", &databasev1.SaveConnectionRequest{Connection: databaseDraft("from url"), PendingId: parse("parse again")})
	change := databaseDraft("shop")
	change.Id, change.SaveMode = first.GetId(), databasev1.DbSaveMode_DB_SAVE_MODE_NEVER
	save("stop saving the password", &databasev1.SaveConnectionRequest{Connection: change})
	duplicate := func(step, name string) *databasev1.DbConnection {
		return contractCall(h, step, client.DuplicateConnection,
			&databasev1.DuplicateConnectionRequest{Id: first.GetId(), Name: name}).GetConnection()
	}
	copied := duplicate("duplicate", "")
	duplicate("duplicate to a taken name", "shop")
	for _, gone := range []*databasev1.DbConnection{first, pending, copied} {
		contractCall(h, "delete "+gone.GetName(), client.DeleteConnection, &databasev1.DeleteConnectionRequest{Id: gone.GetId()})
	}
	contractCall(h, "delete again", client.DeleteConnection, &databasev1.DeleteConnectionRequest{Id: first.GetId()})
	contractCall(h, "list after", client.ListConnections, &databasev1.ListConnectionsRequest{})
}
