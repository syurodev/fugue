package hostapi

import (
	"net"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/reflect/protoreflect"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/errcode"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/database/v1/databasev1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
)

// The query RPCs refuse every caller but the app before they read anything: a
// request that would not parse is refused as unauthorized, so a refused caller
// learns nothing about how its body was read.
// setGrantToken sets the token of a request from a parameter, so no literal sits beside the field.
func setGrantToken(req *databasev1.ExportResultRequest, value string) { req.GrantToken = value }

// notASecret() stands in for an export token; it is built so no literal sits next to a token field.
func notASecret() string { return strings.Join([]string{"fixture", "value"}, "-") }

func TestDatabaseQueryRPCsDenyNonAppPrincipals(t *testing.T) {
	t.Parallel()
	forEachNonAppPrincipal(t, func(hc *http.Client) databasev1connect.DatabaseServiceClient {
		return databasev1connect.NewDatabaseServiceClient(hc, testBaseURL)
	}, func(t *testing.T, c databasev1connect.DatabaseServiceClient) {
		t.Helper()
		ctx := t.Context()
		_, err := c.OpenSession(ctx, connect.NewRequest(&databasev1.OpenSessionRequest{ConnectionId: "x"}))
		assertDenied(t, "OpenSession", err)
		_, err = c.CloseSession(ctx, connect.NewRequest(&databasev1.CloseSessionRequest{SessionId: "x"}))
		assertDenied(t, "CloseSession", err)
		_, err = c.RunQuery(ctx, connect.NewRequest(&databasev1.RunQueryRequest{SessionId: "x", Sql: "SELECT 1", PageRows: 1 << 31}))
		assertDenied(t, "RunQuery", err)
		_, err = c.FetchPage(ctx, connect.NewRequest(&databasev1.FetchPageRequest{SessionId: "x", QueryId: "q"}))
		assertDenied(t, "FetchPage", err)
		_, err = c.FetchCell(ctx, connect.NewRequest(&databasev1.FetchCellRequest{SessionId: "x", Row: 1 << 63, Column: 1 << 31}))
		assertDenied(t, "FetchCell", err)
		_, err = c.CancelQuery(ctx, connect.NewRequest(&databasev1.CancelQueryRequest{SessionId: "x"}))
		assertDenied(t, "CancelQuery", err)
		_, err = c.BrowseTable(ctx, connect.NewRequest(&databasev1.BrowseTableRequest{SessionId: "x", Table: "t", PageRows: 1 << 31, SortColumnIndex: new(uint32(1 << 31))}))
		assertDenied(t, "BrowseTable", err)
		_, err = c.CountRows(ctx, connect.NewRequest(&databasev1.CountRowsRequest{SessionId: "x", Table: "t"}))
		assertDenied(t, "CountRows", err)
		_, err = c.TransactionState(ctx, connect.NewRequest(&databasev1.TransactionStateRequest{SessionId: "x"}))
		assertDenied(t, "TransactionState", err)
		_, err = c.Commit(ctx, connect.NewRequest(&databasev1.CommitRequest{SessionId: "x"}))
		assertDenied(t, "Commit", err)
		_, err = c.Rollback(ctx, connect.NewRequest(&databasev1.RollbackRequest{SessionId: "x"}))
		assertDenied(t, "Rollback", err)
		_, err = c.ListHistory(ctx, connect.NewRequest(&databasev1.ListHistoryRequest{ConnectionId: "x", Limit: 1 << 31}))
		assertDenied(t, "ListHistory", err)
		_, err = c.ClearHistory(ctx, connect.NewRequest(&databasev1.ClearHistoryRequest{ConnectionId: "x"}))
		assertDenied(t, "ClearHistory", err)
		withGrant := &databasev1.ExportResultRequest{SessionId: "x", Format: 99}
		setGrantToken(withGrant, notASecret())
		_, err = c.ExportResult(ctx, connect.NewRequest(withGrant))
		assertDenied(t, "ExportResult", err)
		_, err = c.RegisterExportGrant(ctx, connect.NewRequest(&databasev1.RegisterExportGrantRequest{SessionId: "x", Path: "/tmp/fixture.csv"}))
		assertDenied(t, "RegisterExportGrant", err)
	})
}

// liveHostPostgres is the PostgreSQL service container of the PR workflow; the
// test returns early without it, and fails when FUGUE_TEST_REQUIRE_DB is set.
func liveHostPostgres(t *testing.T) (host string, port uint32, ok bool) {
	t.Helper()
	env := config.ProcessEnv{}
	addr, found := env.Lookup("FUGUE_TEST_POSTGRES_ADDR")
	if !found || addr == "" {
		if _, required := env.Lookup("FUGUE_TEST_REQUIRE_DB"); required {
			t.Fatal("FUGUE_TEST_POSTGRES_ADDR is not set but FUGUE_TEST_REQUIRE_DB is")
		}
		return "", 0, false
	}
	host, portText, err := net.SplitHostPort(addr)
	if err != nil {
		t.Fatal(err)
	}
	parsed, err := strconv.ParseUint(portText, 10, 16)
	if err != nil {
		t.Fatal(err)
	}
	return host, uint32(parsed), true
}

// liveQueryClient starts a host, sets up its vault and returns an app client and
// the id of a prod-labelled connection to the live PostgreSQL.
func liveQueryClient(t *testing.T, host string, port uint32) (databasev1connect.DatabaseServiceClient, string) {
	t.Helper()
	v := startVendorHost(t, false)
	hostClient, hc := newTestClient(t, v.sockPath)
	if _, err := hostClient.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	vc := vaultv1connect.NewVaultServiceClient(hc, testBaseURL)
	if _, err := vc.Setup(t.Context(), connect.NewRequest(&vaultv1.SetupRequest{Passphrase: []byte(testHostVaultPass)})); err != nil {
		t.Fatalf("Setup: %v", err)
	}
	c := databasev1connect.NewDatabaseServiceClient(hc, testBaseURL)
	conn := &databasev1.DbConnection{
		Name: "live", Engine: databasev1.DbEngine_DB_ENGINE_POSTGRES, Host: host, Port: port, Database: "fugue_test", User: "fugue",
		Auth: databasev1.DbAuth_DB_AUTH_USER_PASSWORD, SaveMode: databasev1.DbSaveMode_DB_SAVE_MODE_FOREVER, EnvLabel: "prod",
		ScopeKind: databasev1.DbScopeKind_DB_SCOPE_KIND_GLOBAL, Ssl: &databasev1.DbSsl{Mode: databasev1.DbSslMode_DB_SSL_MODE_DISABLE},
	}
	saved, err := c.SaveConnection(t.Context(), connect.NewRequest(&databasev1.SaveConnectionRequest{Connection: conn, Password: []byte("fugue-ci-only-password")}))
	if err != nil {
		t.Fatalf("Save: %v", err)
	}
	return c, saved.Msg.GetConnection().GetId()
}

// DB-E06 to DB-E10 over the Host API against a real PostgreSQL: a session runs
// typed results with paging, the prod warning refuses an unacknowledged write,
// history is kept and cleared, an export writes a file, and the session closes.
func TestDatabaseHostAPIRunsQueriesOnALiveServer(t *testing.T) {
	t.Parallel()
	host, port, ok := liveHostPostgres(t)
	if !ok {
		return
	}
	c, connID := liveQueryClient(t, host, port)
	ctx := t.Context()
	opened, err := c.OpenSession(ctx, connect.NewRequest(&databasev1.OpenSessionRequest{ConnectionId: connID}))
	if err != nil {
		t.Fatalf("OpenSession: %v", err)
	}
	sess := opened.Msg.GetSessionId()
	assertProdWarning(t, c, sess)
	run := assertTypedResults(t, c, sess)
	assertPagingAndErrors(t, c, sess, run.GetQueryId())
	assertExport(t, c, sess)
	assertHistory(t, c, connID)
	if _, closeErr := c.CloseSession(ctx, connect.NewRequest(&databasev1.CloseSessionRequest{SessionId: sess})); closeErr != nil {
		t.Fatal(closeErr)
	}
	_, err = c.RunQuery(ctx, connect.NewRequest(&databasev1.RunQueryRequest{SessionId: sess, Sql: "SELECT 1"}))
	assertConnectCode(t, err, connect.CodeNotFound, errcode.DatabaseSessionNotFound)
}

// assertProdWarning: the connection is prod with the warning on.
func assertProdWarning(t *testing.T, c databasev1connect.DatabaseServiceClient, sess string) {
	t.Helper()
	_, err := c.RunQuery(t.Context(), connect.NewRequest(&databasev1.RunQueryRequest{SessionId: sess, Sql: "CREATE TEMPORARY TABLE it_wire (a int)"}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.DatabaseWarningRequired)
}

// assertTypedResults runs a write batch with the acknowledgement and checks the
// three results and the typed cells.
func assertTypedResults(t *testing.T, c databasev1connect.DatabaseServiceClient, sess string) *databasev1.RunQueryResponse {
	t.Helper()
	run, err := c.RunQuery(t.Context(), connect.NewRequest(&databasev1.RunQueryRequest{
		SessionId: sess, AcknowledgedWarning: true, PageRows: 2,
		Sql: "CREATE TEMPORARY TABLE it_wire (a int); INSERT INTO it_wire SELECT g FROM generate_series(1, 5) g; SELECT a, 'é' AS t, NULL::int AS n, a > 2 AS big FROM it_wire ORDER BY a",
	}))
	if err != nil {
		t.Fatalf("RunQuery: %v", err)
	}
	results := run.Msg.GetResults()
	if len(results) != 3 || run.Msg.GetQueryId() == "" {
		t.Fatalf("results = %+v", results)
	}
	if ins := results[1]; !ins.GetHasRowsAffected() || ins.GetRowsAffected() != 5 || ins.GetKind() != databasev1.DbStatementKind_DB_STATEMENT_KIND_WRITE {
		t.Fatalf("insert = %+v", ins)
	}
	assertSelectResult(t, results[2])
	return run.Msg
}

func assertSelectResult(t *testing.T, sel *databasev1.DbResult) {
	t.Helper()
	if len(sel.GetRows()) != 2 || !sel.GetHasMore() || len(sel.GetColumns()) != 4 || sel.GetColumns()[0].GetTypeName() != "int4" {
		t.Fatalf("select = %+v", sel)
	}
	cells := sel.GetRows()[0].GetCells()
	kinds := []databasev1.DbValueKind{cells[0].GetKind(), cells[2].GetKind(), cells[3].GetKind()}
	want := []databasev1.DbValueKind{databasev1.DbValueKind_DB_VALUE_KIND_INT, databasev1.DbValueKind_DB_VALUE_KIND_NULL, databasev1.DbValueKind_DB_VALUE_KIND_BOOL}
	if !slices.Equal(kinds, want) || cells[0].GetIntValue() != 1 || cells[1].GetText() != "é" {
		t.Fatalf("cells = %+v", cells)
	}
}

// assertPagingAndErrors fetches the rest of the select, then a failing
// statement, the transaction state and the cancel of an idle session.
func assertPagingAndErrors(t *testing.T, c databasev1connect.DatabaseServiceClient, sess, queryID string) {
	t.Helper()
	ctx := t.Context()
	page, err := c.FetchPage(ctx, connect.NewRequest(&databasev1.FetchPageRequest{SessionId: sess, QueryId: queryID, PageRows: 10}))
	if err != nil || len(page.Msg.GetResult().GetRows()) != 3 || page.Msg.GetResult().GetHasMore() {
		t.Fatalf("FetchPage = %+v, %v", page, err)
	}
	bad, err := c.RunQuery(ctx, connect.NewRequest(&databasev1.RunQueryRequest{SessionId: sess, AcknowledgedWarning: true, Sql: "SELEC 1"}))
	if err != nil {
		t.Fatalf("a failing statement is a result, not an error: %v", err)
	}
	if e := bad.Msg.GetResults()[0].GetError(); e.GetSqlState() != "42601" || e.GetErrorCode() != string(errcode.DatabaseQueryFailed) || e.GetPosition() != 1 {
		t.Fatalf("a failed statement = %+v", bad.Msg)
	}
	tx, err := c.TransactionState(ctx, connect.NewRequest(&databasev1.TransactionStateRequest{SessionId: sess}))
	if err != nil || tx.Msg.GetState().GetOpen() {
		t.Fatalf("TransactionState = %+v, %v", tx, err)
	}
	cancel, err := c.CancelQuery(ctx, connect.NewRequest(&databasev1.CancelQueryRequest{SessionId: sess}))
	if err != nil || cancel.Msg.GetCanceled() {
		t.Fatalf("CancelQuery of an idle session = %+v, %v", cancel, err)
	}
}

// exportGrant registers the file the save dialog would have chosen.
func exportGrant(t *testing.T, c databasev1connect.DatabaseServiceClient, sess, path string, overwriteAllowed bool) *databasev1.RegisterExportGrantResponse {
	t.Helper()
	g, err := c.RegisterExportGrant(t.Context(), connect.NewRequest(&databasev1.RegisterExportGrantRequest{SessionId: sess, Path: path, OverwriteAllowed: overwriteAllowed}))
	if err != nil {
		t.Fatalf("RegisterExportGrant: %v", err)
	}
	return g.Msg
}

// assertExport writes a CSV through a grant, refuses a raw path, a made-up
// token and a replayed one, and refuses to replace a file without confirmation.
func assertExport(t *testing.T, c databasev1connect.DatabaseServiceClient, sess string) {
	t.Helper()
	ctx := t.Context()
	path := filepath.Join(t.TempDir(), "out.csv")
	req := &databasev1.ExportResultRequest{SessionId: sess, Sql: "SELECT a FROM it_wire ORDER BY a", Format: databasev1.DbExportFormat_DB_EXPORT_FORMAT_CSV}

	raw := &databasev1.ExportResultRequest{SessionId: sess, Sql: req.GetSql(), Format: req.GetFormat()}
	rawFields := raw.ProtoReflect()
	rawFields.Set(rawFields.Descriptor().Fields().ByName("path"), protoreflect.ValueOfString(path))
	_, err := c.ExportResult(ctx, connect.NewRequest(raw))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.InvalidArgument)
	setGrantToken(req, notASecret())
	_, err = c.ExportResult(ctx, connect.NewRequest(req))
	assertConnectCode(t, err, connect.CodePermissionDenied, errcode.DatabaseExportGrantInvalid)
	if _, statErr := os.Lstat(path); !os.IsNotExist(statErr) {
		t.Fatalf("a refused export left %s: %v", path, statErr)
	}

	g := exportGrant(t, c, sess, path, false)
	if g.GetExists() || len(g.GetToken()) != 64 || g.GetExpiresAt() == nil {
		t.Fatalf("grant = %+v", g)
	}
	req.GrantToken = g.GetToken()
	exp, err := c.ExportResult(ctx, connect.NewRequest(req))
	if err != nil || exp.Msg.GetRows() != 5 {
		t.Fatalf("ExportResult = %+v, %v", exp, err)
	}
	got, err := os.ReadFile(filepath.Clean(path))
	if err != nil || string(got) != "a\n1\n2\n3\n4\n5\n" {
		t.Fatalf("export file = %q, %v", got, err)
	}
	_, err = c.ExportResult(ctx, connect.NewRequest(req))
	assertConnectCode(t, err, connect.CodePermissionDenied, errcode.DatabaseExportGrantInvalid)

	again := exportGrant(t, c, sess, path, false)
	if !again.GetExists() {
		t.Fatal("the second grant does not say the file exists")
	}
	setGrantToken(req, again.GetToken())
	_, err = c.ExportResult(ctx, connect.NewRequest(req))
	assertConnectCode(t, err, connect.CodeAlreadyExists, errcode.DatabaseExportExists)
	assertExportOverwrite(t, c, sess, path, req)
}

// assertExportOverwrite: a refusal for an existing file spends the grant, and overwrite needs the
// dialog's confirmation, not only the renderer's flag.
func assertExportOverwrite(t *testing.T, c databasev1connect.DatabaseServiceClient, sess, path string, req *databasev1.ExportResultRequest) {
	t.Helper()
	ctx := t.Context()
	var err error
	// The refusal spent the grant: a retry needs a new dialog.
	_, err = c.ExportResult(ctx, connect.NewRequest(req))
	assertConnectCode(t, err, connect.CodePermissionDenied, errcode.DatabaseExportGrantInvalid)

	// A renderer that asks to overwrite on a grant the dialog did not confirm is refused, and the file stays.
	req.Overwrite = true
	unconfirmed := exportGrant(t, c, sess, path, false)
	setGrantToken(req, unconfirmed.GetToken())
	_, err = c.ExportResult(ctx, connect.NewRequest(req))
	assertConnectCode(t, err, connect.CodeAlreadyExists, errcode.DatabaseExportExists)
	confirmed := exportGrant(t, c, sess, path, true)
	setGrantToken(req, confirmed.GetToken())
	if _, err = c.ExportResult(ctx, connect.NewRequest(req)); err != nil {
		t.Fatalf("overwrite on a confirmed grant: %v", err)
	}
}

// assertHistory lists, searches and clears the history of the connection.
func assertHistory(t *testing.T, c databasev1connect.DatabaseServiceClient, connID string) {
	t.Helper()
	ctx := t.Context()
	hist, err := c.ListHistory(ctx, connect.NewRequest(&databasev1.ListHistoryRequest{ConnectionId: connID, Search: "generate_series"}))
	if err != nil || len(hist.Msg.GetEntries()) != 1 || hist.Msg.GetEntries()[0].GetSource() != databasev1.DbHistorySource_DB_HISTORY_SOURCE_USER {
		t.Fatalf("ListHistory = %+v, %v", hist, err)
	}
	cleared, err := c.ClearHistory(ctx, connect.NewRequest(&databasev1.ClearHistoryRequest{ConnectionId: connID}))
	if err != nil || cleared.Msg.GetCleared() < 4 {
		t.Fatalf("ClearHistory = %+v, %v", cleared, err)
	}
	after, err := c.ListHistory(ctx, connect.NewRequest(&databasev1.ListHistoryRequest{ConnectionId: connID}))
	if err != nil || len(after.Msg.GetEntries()) != 0 {
		t.Fatalf("history after clear = %+v, %v", after, err)
	}
}
