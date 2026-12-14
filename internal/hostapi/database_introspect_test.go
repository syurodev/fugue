package hostapi

import (
	"net/http"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/database/v1/databasev1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
)

// introspectionCalls runs every introspection RPC with the same bad-looking
// request (empty names) and hands each outcome to check.
func introspectionCalls(t *testing.T, c databasev1connect.DatabaseServiceClient, id string, check func(rpc string, err error)) {
	t.Helper()
	ctx := t.Context()
	_, err := c.ListSchemas(ctx, connect.NewRequest(&databasev1.ListSchemasRequest{Id: id}))
	check("ListSchemas", err)
	// The unfiltered list has the same gates: the principal, the vault and the connection.
	_, err = c.ListSchemas(ctx, connect.NewRequest(&databasev1.ListSchemasRequest{Id: id, IgnoreFilter: true}))
	check("ListSchemas(ignore_filter)", err)
	_, err = c.ListObjects(ctx, connect.NewRequest(&databasev1.ListObjectsRequest{Id: id, Schema: "s"}))
	check("ListObjects", err)
	_, err = c.DescribeTable(ctx, connect.NewRequest(&databasev1.DescribeTableRequest{Id: id, Schema: "s", Table: "t"}))
	check("DescribeTable", err)
	_, err = c.TableDdl(ctx, connect.NewRequest(&databasev1.TableDdlRequest{Id: id, Schema: "s", Table: "t"}))
	check("TableDdl", err)
	_, err = c.RefreshSchema(ctx, connect.NewRequest(&databasev1.RefreshSchemaRequest{Id: id}))
	check("RefreshSchema", err)
	_, err = c.CompletionSnapshot(ctx, connect.NewRequest(&databasev1.CompletionSnapshotRequest{Id: id}))
	check("CompletionSnapshot", err)
}

// ListSchemas carries the name of the database the server opened.
func TestProtoSchemaListMapsTheDatabaseName(t *testing.T) {
	t.Parallel()
	got := protoSchemaList(&app.DBSchemaList{Database: "orders_prod"})
	if got.GetDatabaseName() != "orders_prod" {
		t.Fatalf("response = %v", got)
	}
}

// Every introspection RPC refuses a caller that is not the app, whatever its
// request holds: the principal is checked before the request is read.
func TestDatabaseIntrospectionDeniesNonAppPrincipals(t *testing.T) {
	t.Parallel()
	forEachNonAppPrincipal(t, func(hc *http.Client) databasev1connect.DatabaseServiceClient {
		return databasev1connect.NewDatabaseServiceClient(hc, testBaseURL)
	}, func(t *testing.T, c databasev1connect.DatabaseServiceClient) {
		t.Helper()
		introspectionCalls(t, c, "x", func(rpc string, err error) { assertDenied(t, rpc, err) })
		// A request that names nothing is still refused as unauthorized.
		introspectionCalls(t, c, "", func(rpc string, err error) { assertDenied(t, rpc, err) })
	})
}

// The app gets typed errors: the vault must be unlocked, and a connection that
// is not there is not found.
func TestDatabaseIntrospectionFailsClosedAndTypesItsErrors(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, false)
	host, hc := newTestClient(t, v.sockPath)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	c := databasev1connect.NewDatabaseServiceClient(hc, testBaseURL)
	introspectionCalls(t, c, idMissing, func(rpc string, err error) {
		if err == nil {
			t.Fatalf("%s worked with a locked vault", rpc)
		}
		assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.FailedPrecondition)
	})
	vc := vaultv1connect.NewVaultServiceClient(hc, testBaseURL)
	if _, err := vc.Setup(t.Context(), connect.NewRequest(&vaultv1.SetupRequest{Passphrase: []byte(testHostVaultPass)})); err != nil {
		t.Fatalf("Setup: %v", err)
	}
	introspectionCalls(t, c, idMissing, func(rpc string, err error) {
		if err == nil {
			t.Fatalf("%s worked for a connection that does not exist", rpc)
		}
		assertConnectCode(t, err, connect.CodeNotFound, errcode.DatabaseNotFound)
	})
}

// The wire form keeps a hostile name exactly in name and the escaped text in
// display, marks the direction of a key and survives marshalling.
func TestProtoTableDescriptionKeepsNamesExact(t *testing.T) {
	t.Parallel()
	const evil = "a\"b;c\n\u202ed"
	const shown = `a"b;c\u{000A}\u{202E}d`
	id := app.DBIdent{Name: evil, Display: shown}
	d := &app.DBTableDescription{
		Schema: id, Name: id, Kind: "materialized_view", EstimatedRows: -1,
		Columns:      []app.DBColumn{{Name: id, Ordinal: 3, Type: "text", Sensitive: true, Generated: "stored"}},
		PrimaryKey:   &app.DBKey{Name: "pk", Columns: []app.DBIdent{id}},
		ForeignKeys:  []app.DBForeignKey{{Name: "out", Direction: "outgoing", Schema: id, Table: id, RefSchema: id, RefTable: id, Columns: []app.DBIdent{id}, RefColumns: []app.DBIdent{id}}},
		ReferencedBy: []app.DBForeignKey{{Name: "in", Direction: "incoming", Schema: id, Table: id, RefSchema: id, RefTable: id}},
		Warnings:     []app.DBCatalogWarning{{Code: "permission_denied", Schema: "s"}},
	}
	out := protoTableDescription(d)
	if out.GetName().GetName() != evil || out.GetName().GetDisplay() != shown || out.GetKind() != databasev1.DbObjectKind_DB_OBJECT_KIND_MATERIALIZED_VIEW ||
		out.GetEstimatedRows() != -1 || !out.GetColumns()[0].GetSensitive() || out.GetColumns()[0].GetOrdinal() != 3 ||
		!out.GetForeignKeys()[0].GetOutgoing() || out.GetReferencedBy()[0].GetOutgoing() || out.GetWarnings()[0].GetCode() != "permission_denied" {
		t.Fatalf("description = %+v", out)
	}
	if _, err := proto.Marshal(out); err != nil {
		t.Fatal(err)
	}
}
