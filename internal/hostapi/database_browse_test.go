package hostapi

import (
	"context"
	"fmt"
	"os"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/platform/errcode"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/database/v1/databasev1connect"
)

// The table workbench over the Host API against a real PostgreSQL (FUG-292): a
// browse with a filter and a sort, the exact count, a foreign key jump whose
// values stay values, and the refusal of a filter that would end the statement.
const publicSchema = "public"

func TestDatabaseHostAPIBrowsesATableOnALiveServer(t *testing.T) {
	t.Parallel()
	host, port, ok := liveHostPostgres(t)
	if !ok {
		return
	}
	c, connID := liveQueryClient(t, host, port)
	opened, err := c.OpenSession(t.Context(), connect.NewRequest(&databasev1.OpenSessionRequest{ConnectionId: connID}))
	if err != nil {
		t.Fatalf("OpenSession: %v", err)
	}
	sess := opened.Msg.GetSessionId()
	parent, child := fmt.Sprintf("fug292_wire_p_%d", os.Getpid()), fmt.Sprintf("fug292_wire_c_%d", os.Getpid())
	setupBrowseTables(t, c, sess, parent, child)
	assertBrowseFilterAndSort(t, c, sess, parent)
	assertFKJump(t, c, sess, parent, child)
	assertCount(t, c, sess, parent)
}

// setupBrowseTables makes a parent and a child table (the session is prod, so the
// writes are acknowledged) and drops them when the test ends.
func setupBrowseTables(t *testing.T, c databasev1connect.DatabaseServiceClient, sess, parent, child string) {
	t.Helper()
	run := func(sql string) error {
		_, err := c.RunQuery(context.WithoutCancel(t.Context()), connect.NewRequest(&databasev1.RunQueryRequest{SessionId: sess, AcknowledgedWarning: true, Sql: sql}))
		if err != nil {
			return fmt.Errorf("run: %w", err)
		}
		return nil
	}
	t.Cleanup(func() {
		if err := run(fmt.Sprintf("DROP TABLE IF EXISTS %s, %s", child, parent)); err != nil {
			t.Errorf("drop: %v", err)
		}
	})
	setup := fmt.Sprintf(`CREATE TABLE %[1]s (code text PRIMARY KEY, n int);
		CREATE TABLE %[2]s (id int PRIMARY KEY, code text CONSTRAINT %[2]s_fk REFERENCES %[1]s (code));
		INSERT INTO %[1]s VALUES ('a', 1), ('b', 2), ('x'' OR ''1''=''1', 3);
		INSERT INTO %[2]s VALUES (1, 'b')`, parent, child)
	if err := run(setup); err != nil {
		t.Fatalf("setup: %v", err)
	}
}

// A prod connection with the warning on still browses without an acknowledgement:
// a browse is a read.
func assertBrowseFilterAndSort(t *testing.T, c databasev1connect.DatabaseServiceClient, sess, parent string) {
	t.Helper()
	ctx := t.Context()
	got, err := c.BrowseTable(ctx, connect.NewRequest(&databasev1.BrowseTableRequest{
		SessionId: sess, Schema: publicSchema, Table: parent, Filter: "n > 1 -- comment", SortColumnIndex: new(uint32(1)), SortDesc: true, PageRows: 10,
	}))
	if err != nil || len(got.Msg.GetResult().GetRows()) != 2 || got.Msg.GetResult().GetRows()[0].GetCells()[0].GetText() != "x' OR '1'='1" || got.Msg.GetAppliedFilter() != "n > 1 -- comment" {
		t.Fatalf("BrowseTable = %+v, %v", got, err)
	}
	_, err = c.BrowseTable(ctx, connect.NewRequest(&databasev1.BrowseTableRequest{SessionId: sess, Schema: publicSchema, Table: parent, Filter: "true; DROP TABLE " + parent}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.DatabaseInvalidFilter)
	_, err = c.BrowseTable(ctx, connect.NewRequest(&databasev1.BrowseTableRequest{SessionId: sess, Schema: publicSchema, Table: parent, SortColumnIndex: new(uint32(9))}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.InvalidArgument)
}

func assertFKJump(t *testing.T, c databasev1connect.DatabaseServiceClient, sess, parent, child string) {
	t.Helper()
	jump, err := c.BrowseTable(t.Context(), connect.NewRequest(&databasev1.BrowseTableRequest{
		SessionId: sess, Schema: publicSchema, Table: parent,
		FkJump: &databasev1.DbFkJump{
			SourceSchema: publicSchema, SourceTable: child, ForeignKey: child + "_fk",
			Values: []*databasev1.DbValue{{Kind: databasev1.DbValueKind_DB_VALUE_KIND_TEXT, Text: "x' OR '1'='1"}},
		},
	}))
	if err != nil || len(jump.Msg.GetResult().GetRows()) != 1 || jump.Msg.GetResult().GetRows()[0].GetCells()[1].GetIntValue() != 3 {
		t.Fatalf("FK jump = %+v, %v", jump, err)
	}
}

func assertCount(t *testing.T, c databasev1connect.DatabaseServiceClient, sess, parent string) {
	t.Helper()
	ctx := t.Context()
	count, err := c.CountRows(ctx, connect.NewRequest(&databasev1.CountRowsRequest{SessionId: sess, Schema: publicSchema, Table: parent, Filter: "n >= 2"}))
	if err != nil || count.Msg.GetRows() != 2 || count.Msg.GetError() != nil {
		t.Fatalf("CountRows = %+v, %v", count, err)
	}
	bad, err := c.CountRows(ctx, connect.NewRequest(&databasev1.CountRowsRequest{SessionId: sess, Schema: publicSchema, Table: parent, Filter: "nope = 1"}))
	if err != nil || bad.Msg.GetError().GetSqlState() != "42703" {
		t.Fatalf("CountRows with a bad column = %+v, %v", bad, err)
	}
}
