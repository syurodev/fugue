package database

import (
	"context"
	"fmt"
	"strings"
	"testing"

	"github.com/jackc/pgx/v5"
)

// serverDefaultDatabase asks the server which database a login with no database
// name opens, the way the connection under test reaches it.
func serverDefaultDatabase(t *testing.T, srv liveServer, user string) string {
	t.Helper()
	cfg, err := pgx.ParseConfig(fmt.Sprintf("host=%s port=%d user=%s password=%s sslmode=disable", srv.host, srv.port, user, itPhrase))
	if err != nil {
		t.Fatal(err)
	}
	conn, err := pgx.ConnectConfig(t.Context(), cfg)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := conn.Close(context.WithoutCancel(t.Context())); closeErr != nil {
			t.Error(closeErr)
		}
	})
	var name string
	if err = conn.QueryRow(t.Context(), "SELECT current_database()").Scan(&name); err != nil {
		t.Fatal(err)
	}
	return name
}

// FUG-315: a PostgreSQL connection saved with no database lists the schemas of
// the database the server opens for it and reports that database's name.
func TestFUG315ConnectionWithoutDatabaseListsTheDefaultDatabase(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EnginePostgres {
			continue
		}
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			// A login with no database name opens the database named after it, which
			// the CI server does not have for its own user: make a role and one.
			l := newCatalogLive(t, srv)
			user := strings.ReplaceAll(l.prefix, "_", "") + "dflt"
			l.cleanup("DROP DATABASE IF EXISTS "+quotePG(user)+" WITH (FORCE)", "DROP ROLE IF EXISTS "+quotePG(user))
			l.admin.exec(fmt.Sprintf("CREATE ROLE %s LOGIN PASSWORD '%s'", quotePG(user), itPhrase))
			l.admin.exec(fmt.Sprintf("CREATE DATABASE %s OWNER %s", quotePG(user), quotePG(user)))
			c := srv.conn()
			c.User, c.Database = user, ""
			id := l.f.saveLive(&c).ID
			list, err := l.f.svc.ListSchemas(t.Context(), id, "", "")
			if err != nil {
				t.Fatal(err)
			}
			if want := serverDefaultDatabase(t, srv, user); list.Database != want || want != user {
				t.Fatalf("reported database %q, the server opened %q, want %q", list.Database, want, user)
			}
			if !hasSchema(list, schemaPublic) {
				t.Fatalf("the default database lists no %s schema: %+v", schemaPublic, list.Schemas)
			}
		})
	}
}

func hasSchema(l *SchemaList, name string) bool {
	for i := range l.Schemas {
		if l.Schemas[i].Name.Name == name {
			return true
		}
	}
	return false
}
