package database

import (
	"testing"
)

// FUG-305: DDL that runs inside a DO block is invisible to the classifier (the
// statement is unknown), and it must still drop the cached catalog.
func TestUnknownStatementInvalidatesTheCatalog(t *testing.T) {
	t.Parallel()
	livePG(t, func(l *catalogLive) {
		schema := l.schema("doblock")
		quoted := quotePG(schema)
		l.cleanup("DROP SCHEMA IF EXISTS " + quoted + " CASCADE")
		l.admin.exec("CREATE SCHEMA " + quoted)
		l.admin.exec("CREATE TABLE " + quoted + ".before (id int)")
		id := l.save(itUser)
		ctx := t.Context()
		before, err := l.f.svc.ListObjects(ctx, id, "", "", schema)
		if err != nil || objectNames(before)["before"] != KindTable {
			t.Fatalf("ListObjects = %+v, %v", before, err)
		}
		info, err := l.f.svc.OpenSession(ctx, id, testWS)
		if err != nil {
			t.Fatal(err)
		}
		lv := &live{t: t, f: l.f, srv: l.srv}
		lv.run(info.ID, "DO $$ BEGIN CREATE TABLE "+quoted+".made_in_do (id int); END $$")
		after, err := l.f.svc.ListObjects(ctx, id, "", "", schema)
		if err != nil || objectNames(after)["made_in_do"] != KindTable {
			t.Fatalf("the table made in the DO block is not listed: %+v, %v", objectNames(after), err)
		}
	})
}
