package hostapi

import (
	"bytes"
	"net"
	"net/http"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/platform/errcode"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/database/v1/databasev1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	secretsv1 "github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1/secretsv1connect"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
)

const testDBCanary = "db-password-6d1f-correct-horse"

const (
	principalCLI     = "cli principal"
	principalSession = "session"
	idMissing        = "missing"
)

// forEachNonAppPrincipal runs check against a client of the service for every
// caller that is not the app: no Hello at all, a CLI, and a vendor session.
func forEachNonAppPrincipal[C any](t *testing.T, newClient func(hc *http.Client) C, check func(*testing.T, C)) {
	t.Helper()
	v := startTokenHost(t, "")
	clients := map[string]func(t *testing.T) *http.Client{
		"no hello": func(t *testing.T) *http.Client {
			t.Helper()
			_, hc := newTestClient(t, v.sockPath)
			return hc
		},
		principalCLI: func(t *testing.T) *http.Client {
			t.Helper()
			host, hc := newTestClient(t, v.sockPath)
			if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
				t.Fatalf("Hello cli: %v", err)
			}
			return hc
		},
		principalSession: func(t *testing.T) *http.Client {
			t.Helper()
			wsID := v.workspaceWithRoot(t, t.TempDir())
			_ = v.readySession(t, "db-deny-1", wsID, "")
			_, sessHTTP, err := attachSession(t, v.sockPath, sessionTokens(t, 1)[0])
			if err != nil {
				t.Fatal(err)
			}
			return sessHTTP
		},
	}
	for name, mk := range clients {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			check(t, newClient(mk(t)))
		})
	}
}

func TestDatabaseHostAPIDeniesNonAppAndSessionPrincipals(t *testing.T) {
	t.Parallel()
	forEachNonAppPrincipal(t, func(hc *http.Client) databasev1connect.DatabaseServiceClient {
		return databasev1connect.NewDatabaseServiceClient(hc, testBaseURL)
	}, assertAllDatabaseRPCsDenied)
}

func assertAllDatabaseRPCsDenied(t *testing.T, c databasev1connect.DatabaseServiceClient) {
	t.Helper()
	ctx := t.Context()
	_, err := c.ListConnections(ctx, connect.NewRequest(&databasev1.ListConnectionsRequest{}))
	assertDenied(t, "ListConnections", err)
	_, err = c.GetConnection(ctx, connect.NewRequest(&databasev1.GetConnectionRequest{Id: "x"}))
	assertDenied(t, "GetConnection", err)
	_, err = c.SaveConnection(ctx, connect.NewRequest(&databasev1.SaveConnectionRequest{Connection: &databasev1.DbConnection{}}))
	assertDenied(t, "SaveConnection", err)
	// A request that would not parse must still be refused as unauthorized: the
	// caller learns nothing about how its body was read.
	_, err = c.SaveConnection(ctx, connect.NewRequest(&databasev1.SaveConnectionRequest{}))
	assertDenied(t, "SaveConnection without a connection", err)
	_, err = c.SaveConnection(ctx, connect.NewRequest(&databasev1.SaveConnectionRequest{Connection: &databasev1.DbConnection{Port: 70000}}))
	assertDenied(t, "SaveConnection with a bad port", err)
	_, err = c.DeleteConnection(ctx, connect.NewRequest(&databasev1.DeleteConnectionRequest{Id: "x"}))
	assertDenied(t, "DeleteConnection", err)
	_, err = c.DuplicateConnection(ctx, connect.NewRequest(&databasev1.DuplicateConnectionRequest{Id: "x"}))
	assertDenied(t, "DuplicateConnection", err)
	_, err = c.ParseConnectionURL(ctx, connect.NewRequest(&databasev1.ParseConnectionURLRequest{Url: "postgres://u@h/d"}))
	assertDenied(t, "ParseConnectionURL", err)
	_, err = c.ListDatabases(ctx, connect.NewRequest(&databasev1.ListDatabasesRequest{Id: "x"}))
	assertDenied(t, "ListDatabases", err)
	_, err = c.ProvidePassword(ctx, connect.NewRequest(&databasev1.ProvidePasswordRequest{Id: "x", Password: []byte("s")}))
	assertDenied(t, "ProvidePassword", err)
	stream, err := c.TestConnection(ctx, connect.NewRequest(&databasev1.TestConnectionRequest{Connection: &databasev1.DbConnection{Port: 70000}}))
	if err == nil {
		for stream.Receive() {
		}
		err = stream.Err()
		closeQuietly(stream)
	}
	assertDenied(t, "TestConnection", err)
}

func dbTestConnection(name string) *databasev1.DbConnection {
	return &databasev1.DbConnection{
		Name: name, Engine: databasev1.DbEngine_DB_ENGINE_POSTGRES, Host: "db.example.internal", Database: "app", User: "app_user",
		Auth: databasev1.DbAuth_DB_AUTH_USER_PASSWORD, SaveMode: databasev1.DbSaveMode_DB_SAVE_MODE_FOREVER,
		EnvLabel: "uat", ScopeKind: databasev1.DbScopeKind_DB_SCOPE_KIND_GLOBAL,
		Ssl: &databasev1.DbSsl{Mode: databasev1.DbSslMode_DB_SSL_MODE_VERIFY_FULL, CaPath: "/etc/ssl/ca.pem"},
	}
}

func assertNoDBSecretOnTheWire(t *testing.T, msgs ...proto.Message) {
	t.Helper()
	for _, m := range msgs {
		raw, err := proto.Marshal(m)
		if err != nil || bytes.Contains(raw, []byte(testDBCanary)) {
			t.Fatalf("a response carries the password: %v", err)
		}
	}
}

// DB-E01 and DB-E03 over the wire: a password goes in, only has_password comes
// out, it lands in the secret store as an internal record, defaults hold, and a
// locked vault shows only id, name and scope.
func TestDatabaseHostAPIRoundTripNeverReturnsThePassword(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, false)
	host, hc := newTestClient(t, v.sockPath)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	c := databasev1connect.NewDatabaseServiceClient(hc, testBaseURL)
	vc := vaultv1connect.NewVaultServiceClient(hc, testBaseURL)
	ctx := t.Context()

	// Locked vault: Save fails closed.
	_, err := c.SaveConnection(ctx, connect.NewRequest(&databasev1.SaveConnectionRequest{Connection: dbTestConnection("early")}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.FailedPrecondition)
	if _, setupErr := vc.Setup(ctx, connect.NewRequest(&vaultv1.SetupRequest{Passphrase: []byte(testHostVaultPass)})); setupErr != nil {
		t.Fatalf("Setup: %v", setupErr)
	}
	assertDatabaseSaveAndReads(t, c, secretsv1connect.NewSecretServiceClient(hc, testBaseURL))
	assertDatabaseTypedErrors(t, c)
	assertDatabaseParseAndTest(t, c)
	assertDatabaseTestStream(t, c)

	if _, lockErr := vc.Lock(ctx, connect.NewRequest(&vaultv1.LockRequest{})); lockErr != nil {
		t.Fatalf("Lock: %v", lockErr)
	}
	locked, err := c.ListConnections(ctx, connect.NewRequest(&databasev1.ListConnectionsRequest{}))
	if err != nil || !locked.Msg.GetDetailsWithheld() || len(locked.Msg.GetConnections()) != 2 {
		t.Fatalf("locked List = %+v, %v", locked, err)
	}
	for _, conn := range locked.Msg.GetConnections() {
		want := &databasev1.DbConnection{Id: conn.GetId(), Name: conn.GetName(), ScopeKind: databasev1.DbScopeKind_DB_SCOPE_KIND_GLOBAL}
		if !proto.Equal(conn, want) {
			t.Fatalf("locked entry = %+v, want only id, name and scope", conn)
		}
	}
}

// sameButTimes compares two connections but for their timestamps: the store
// keeps milliseconds.
func sameButTimes(t *testing.T, a, b *databasev1.DbConnection) bool {
	t.Helper()
	ca, okA := proto.Clone(a).(*databasev1.DbConnection)
	cb, okB := proto.Clone(b).(*databasev1.DbConnection)
	if !okA || !okB {
		t.Fatal("clone is not a connection")
	}
	ca.CreatedAt, ca.UpdatedAt, cb.CreatedAt, cb.UpdatedAt = nil, nil, nil, nil
	return proto.Equal(ca, cb)
}

func assertDatabaseSaveAndReads(t *testing.T, c databasev1connect.DatabaseServiceClient, sc secretsv1connect.SecretServiceClient) {
	t.Helper()
	ctx := t.Context()
	saved, err := c.SaveConnection(ctx, connect.NewRequest(&databasev1.SaveConnectionRequest{Connection: dbTestConnection("shop"), Password: []byte(testDBCanary)}))
	if err != nil {
		t.Fatalf("Save: %v", err)
	}
	conn := saved.Msg.GetConnection()
	if conn.GetId() == "" || !conn.GetHasPassword() || conn.GetPort() != 5432 || conn.GetEnvLabel() != "uat" || conn.GetProdLike() {
		t.Fatalf("Save response = %+v", saved.Msg)
	}
	assertDatabaseDefaults(t, conn)
	got, err := c.GetConnection(ctx, connect.NewRequest(&databasev1.GetConnectionRequest{Id: conn.GetId()}))
	if err != nil || !sameButTimes(t, got.Msg.GetConnection(), conn) {
		t.Fatalf("Get = %+v, %v", got, err)
	}
	assertNoDBSecretOnTheWire(t, saved.Msg, got.Msg)
	assertDatabaseListAndDuplicate(t, c, sc, conn.GetId())
}

func assertDatabaseListAndDuplicate(t *testing.T, c databasev1connect.DatabaseServiceClient, sc secretsv1connect.SecretServiceClient, id string) {
	t.Helper()
	ctx := t.Context()
	list, err := c.ListConnections(ctx, connect.NewRequest(&databasev1.ListConnectionsRequest{}))
	if err != nil || len(list.Msg.GetConnections()) != 1 || list.Msg.GetDetailsWithheld() {
		t.Fatalf("List = %+v, %v", list, err)
	}
	dup, err := c.DuplicateConnection(ctx, connect.NewRequest(&databasev1.DuplicateConnectionRequest{Id: id}))
	if err != nil || dup.Msg.GetConnection().GetHasPassword() || dup.Msg.GetConnection().GetName() != "shop (copy)" {
		t.Fatalf("Duplicate = %+v, %v; has_password must be false", dup, err)
	}
	assertNoDBSecretOnTheWire(t, list.Msg, dup.Msg)
	stored, err := sc.ListSecrets(ctx, connect.NewRequest(&secretsv1.ListSecretsRequest{}))
	// The password is an internal record, absent from the Secrets screen.
	if err != nil || len(stored.Msg.GetSecrets()) != 0 {
		t.Fatalf("ListSecrets shows a database record: %+v, %v", stored, err)
	}
}

// assertDatabaseDefaults checks what the host fills in: warn before prod writes
// is on when the client did not say, and the SSL settings round trip.
func assertDatabaseDefaults(t *testing.T, conn *databasev1.DbConnection) {
	t.Helper()
	if conn.WarnBeforeProdWrites == nil || !conn.GetWarnBeforeProdWrites() {
		t.Fatalf("warn_before_prod_writes = %v, want true by default", conn.WarnBeforeProdWrites)
	}
	if conn.GetSsl().GetMode() != databasev1.DbSslMode_DB_SSL_MODE_VERIFY_FULL || conn.GetSsl().GetCaPath() != "/etc/ssl/ca.pem" {
		t.Fatalf("ssl = %+v", conn.GetSsl())
	}
}

func assertDatabaseTypedErrors(t *testing.T, c databasev1connect.DatabaseServiceClient) {
	t.Helper()
	ctx := t.Context()
	_, err := c.GetConnection(ctx, connect.NewRequest(&databasev1.GetConnectionRequest{Id: idMissing}))
	assertConnectCode(t, err, connect.CodeNotFound, errcode.DatabaseNotFound)
	_, err = c.SaveConnection(ctx, connect.NewRequest(&databasev1.SaveConnectionRequest{Connection: dbTestConnection("shop")}))
	assertConnectCode(t, err, connect.CodeAlreadyExists, errcode.DatabaseNameTaken)
	noLabel := dbTestConnection("nolabel")
	noLabel.EnvLabel = ""
	_, err = c.SaveConnection(ctx, connect.NewRequest(&databasev1.SaveConnectionRequest{Connection: noLabel}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.DatabaseInvalidConnection)
	badPort := dbTestConnection("badport")
	badPort.Port = 70000
	_, err = c.SaveConnection(ctx, connect.NewRequest(&databasev1.SaveConnectionRequest{Connection: badPort}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.DatabaseInvalidConnection)
	_, err = c.SaveConnection(ctx, connect.NewRequest(&databasev1.SaveConnectionRequest{}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.InvalidArgument)
	_, err = c.ParseConnectionURL(ctx, connect.NewRequest(&databasev1.ParseConnectionURLRequest{Url: "postgres://u:" + testDBCanary + "@h:badport/d"}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.DatabaseInvalidURL)
	if bytes.Contains([]byte(err.Error()), []byte(testDBCanary)) {
		t.Fatalf("the URL error echoes the password: %v", err)
	}
}

// ParseConnectionURL and TestConnection over the wire. The test targets a closed
// loopback port, so it ends at the TCP step; nothing on the stream carries the
// password.
func assertDatabaseParseAndTest(t *testing.T, c databasev1connect.DatabaseServiceClient) {
	t.Helper()
	ctx := t.Context()
	parsed, err := c.ParseConnectionURL(ctx, connect.NewRequest(&databasev1.ParseConnectionURLRequest{Url: "jdbc:postgresql://db.example.internal:6543/shop?user=u&password=" + testDBCanary + "&sslmode=verify-ca"}))
	if err != nil {
		t.Fatal(err)
	}
	pc := parsed.Msg.GetConnection()
	if !parsed.Msg.GetPasswordPresent() || parsed.Msg.GetPendingId() == "" || pc.GetPort() != 6543 || pc.GetUser() != "u" ||
		pc.GetSsl().GetMode() != databasev1.DbSslMode_DB_SSL_MODE_VERIFY_CA {
		t.Fatalf("ParseConnectionURL = %+v", parsed.Msg)
	}
	assertNoDBSecretOnTheWire(t, parsed.Msg)
}

// assertDatabaseTestStream tests a connection to a closed loopback port: the
// stream ends at the TCP step and nothing on it carries the password.
func assertDatabaseTestStream(t *testing.T, c databasev1connect.DatabaseServiceClient) {
	t.Helper()
	ctx := t.Context()
	var lc net.ListenConfig
	ln, err := lc.Listen(ctx, "tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	tcp, isTCP := ln.Addr().(*net.TCPAddr)
	if !isTCP {
		t.Fatalf("listener address %T", ln.Addr())
	}
	port := safeUint32(tcp.Port)
	closeQuietly(ln)
	target := dbTestConnection("probe")
	target.Host, target.Port, target.Ssl = "127.0.0.1", port, &databasev1.DbSsl{Mode: databasev1.DbSslMode_DB_SSL_MODE_DISABLE}
	stream, err := c.TestConnection(ctx, connect.NewRequest(&databasev1.TestConnectionRequest{Connection: target, Password: []byte(testDBCanary)}))
	if err != nil {
		t.Fatal(err)
	}
	defer closeQuietly(stream)
	var result *databasev1.DbTestResult
	for stream.Receive() {
		assertNoDBSecretOnTheWire(t, stream.Msg())
		if r := stream.Msg().GetResult(); r != nil {
			result = r
		}
	}
	if stream.Err() != nil || result == nil || result.GetOk() || result.GetFailed().GetStep() != databasev1.DbStep_DB_STEP_TCP ||
		result.GetFailed().GetErrorCode() != string(errcode.DatabaseUnreachable) {
		t.Fatalf("TestConnection result = %+v, %v", result, stream.Err())
	}
}
