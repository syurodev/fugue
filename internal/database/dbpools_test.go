package database

import (
	"fmt"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	dbZero = "db0"
	dbOne  = "db1"
)

// extraConn is a connection saved with no database, and the server lists n
// databases for it.
func (f *fixture) extraConn(n int) Connection {
	f.t.Helper()
	dbs := make([]string, n)
	for i := range dbs {
		dbs[i] = fmt.Sprintf("db%d", i)
	}
	f.driver.mu.Lock()
	f.driver.dbs = dbs
	f.driver.mu.Unlock()
	c := pgConn("a")
	c.Database = ""
	return f.saveWithPassword(&c)
}

func (f *fixture) acquireDB(id, db string) (*Lease, error) {
	f.t.Helper()
	conn, err := f.svc.Get(f.t.Context(), id, "")
	if err != nil {
		f.t.Fatal(err)
	}
	return f.svc.acquireFor(f.t.Context(), &conn, "", db)
}

// FUG-316: a database of the server's list gets its own pool, built from the
// stored connection with only the database changed; the pool is shared by later
// leases.
func TestFUG316DatabasePoolUsesTheStoredConnectionWithAnotherDatabase(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	saved := f.extraConn(3)
	l1, err := f.acquireDB(saved.ID, dbOne)
	if err != nil {
		t.Fatal(err)
	}
	l2, err := f.acquireDB(saved.ID, dbOne)
	if err != nil {
		t.Fatal(err)
	}
	// The main pool opened to list the databases, the extra one for db1.
	if f.driver.opened() != 2 || l1.Handle() != l2.Handle() {
		t.Fatalf("%d pools opened, want the connection's own and one for db1", f.driver.opened())
	}
	own, extra := f.driver.specs[0], f.driver.specs[1]
	if own.Database != "" || extra.Database != dbOne {
		t.Fatalf("databases = %q, %q", own.Database, extra.Database)
	}
	assertExtraSpec(t, own, extra)
	l1.Release()
	l2.Release()
}

// assertExtraSpec checks that an extra pool is read-only and reuses the stored
// user, TLS and password of the own pool.
func assertExtraSpec(t *testing.T, own, extra *Spec) {
	t.Helper()
	if !extra.ReadOnly || own.ReadOnly {
		t.Fatalf("read-only: extra pool %v, own pool %v; want true and false", extra.ReadOnly, own.ReadOnly)
	}
	if extra.User != own.User || extra.TLS == nil || own.TLS == nil || extra.TLS.ServerName != own.TLS.ServerName || string(extra.Password) != testPassword {
		t.Fatalf("the extra pool does not reuse the stored endpoint and credentials: %+v", extra)
	}
}

// FUG-316: a name the server does not list, or that is not a valid identifier,
// is refused before any pool opens; a connection with a database keeps to it.
func TestFUG316DatabaseOutsideTheListIsRefused(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	saved := f.extraConn(2)
	for _, name := range []string{"unlisted", "db0\x00", "db0; DROP", string(make([]byte, MaxIdentBytes+1))} {
		if _, err := f.acquireDB(saved.ID, name); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Fatalf("database %q: error = %v, want invalid_argument", name, err)
		}
	}
	if f.driver.opened() > 1 {
		t.Fatalf("%d pools opened, a refused name must open none", f.driver.opened())
	}
	pinned := pgConn("pinned")
	ps := f.saveWithPassword(&pinned)
	if _, err := f.acquireDB(ps.ID, "postgres"); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("a connection with a database: error = %v, want invalid_argument", err)
	}
	l, err := f.acquireDB(ps.ID, testDB)
	if err != nil {
		t.Fatal(err)
	}
	l.Release()
}

// FUG-316: the list of databases is reused within its time to live and read
// again after it and after a Save.
func TestFUG316DatabaseListIsCachedBriefly(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	saved := f.extraConn(2)
	listed := func() int {
		f.driver.mu.Lock()
		defer f.driver.mu.Unlock()
		return len(f.driver.dbs)
	}
	if _, err := f.svc.listedDatabases(t.Context(), saved.ID, ""); err != nil {
		t.Fatal(err)
	}
	f.driver.mu.Lock()
	f.driver.dbs = []string{dbZero, dbOne, "db2"}
	f.driver.mu.Unlock()
	info, err := f.svc.listedDatabases(t.Context(), saved.ID, "")
	if names := info.names; err != nil || len(names) != 2 || listed() != 3 {
		t.Fatalf("a second call inside the TTL read again: %v %v", info.names, err)
	}
	f.clk.Advance(DatabaseListTTL)
	if info, err = f.svc.listedDatabases(t.Context(), saved.ID, ""); err != nil || len(info.names) != 3 {
		t.Fatalf("after the TTL: %v %v", info.names, err)
	}
	f.driver.mu.Lock()
	f.driver.dbs = []string{dbZero}
	f.driver.mu.Unlock()
	c := saved
	c.Database = ""
	if _, err = f.svc.Save(t.Context(), &SaveInput{Config: c}); err != nil {
		t.Fatal(err)
	}
	if info, err = f.svc.listedDatabases(t.Context(), saved.ID, ""); err != nil || len(info.names) != 1 {
		t.Fatalf("after a Save: %v %v", info.names, err)
	}
}

// FUG-316: a connection keeps at most MaxExtraPools extra pools; the least
// recently used one with no lease is closed first, and one in use never is.
func TestFUG316ExtraPoolCapClosesTheLeastRecentlyUsed(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	saved := f.extraConn(MaxExtraPools + 3)
	held := make([]*Lease, MaxExtraPools)
	for i := range held {
		l, err := f.acquireDB(saved.ID, fmt.Sprintf("db%d", i))
		if err != nil {
			t.Fatal(err)
		}
		held[i] = l
	}
	// Every extra pool is in use: another database is refused, nothing closes.
	if _, err := f.acquireDB(saved.ID, "db4"); errcode.CodeOf(err) != errcode.Unavailable {
		t.Fatalf("error = %v, want unavailable at the cap with every pool in use", err)
	}
	// Handles: 0 is the connection's own, 1.. are db0...
	for i := range f.driver.opened() {
		f.assertOpen(f.driver.handle(i))
	}
	// db2 was used last of the released ones: release db1, then db0, then db2.
	held[1].Release()
	held[0].Release()
	held[2].Release()
	f.barrier()
	l, err := f.acquireDB(saved.ID, "db4")
	if err != nil {
		t.Fatal(err)
	}
	awaitClosed(t, f.driver.handle(2)) // db1 was released first, so it is the least recently used
	f.assertOpen(f.driver.handle(1))
	f.assertOpen(f.driver.handle(3))
	f.assertOpen(f.driver.handle(4))
	l.Release()
	held[3].Release()
}

// assertConnClosed checks that every pool opened so far is closed and that the
// cache of a database of the connection is gone.
func (f *fixture) assertConnClosed(key catalogKey) {
	f.t.Helper()
	for i := range f.driver.opened() {
		awaitClosed(f.t, f.driver.handle(i))
	}
	f.svc.catalog.mu.Lock()
	_, kept := f.svc.catalog.entries[key]
	f.svc.catalog.mu.Unlock()
	if kept {
		f.t.Fatal("the cache of the database survived")
	}
}

// openWithCache opens the pool of db1 and caches an entry of it.
func (f *fixture) openWithCache(saved *Connection) catalogKey {
	f.t.Helper()
	l, err := f.acquireDB(saved.ID, dbOne)
	if err != nil {
		f.t.Fatal(err)
	}
	l.Release()
	key := catalogKey{conn: saved.ID, database: dbOne, schema: "s"}
	f.svc.catalog.store(key, 1, 1, f.svc.catalog.epoch(saved.ID), 1, func(*catalogEntry) bool { return true })
	f.barrier()
	return key
}

// FUG-316: a Save closes every pool of the connection and drops what its
// databases cached.
func TestFUG316SaveClosesTheDatabasePools(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	saved := f.extraConn(2)
	key := f.openWithCache(&saved)
	if _, err := f.svc.Save(t.Context(), &SaveInput{Config: saved}); err != nil {
		t.Fatal(err)
	}
	f.assertConnClosed(key)
}

// FUG-316: a Delete does the same.
func TestFUG316DeleteClosesTheDatabasePools(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	saved := f.extraConn(2)
	key := f.openWithCache(&saved)
	if err := f.svc.Delete(t.Context(), saved.ID, ""); err != nil {
		t.Fatal(err)
	}
	f.assertConnClosed(key)
}

// FUG-316: a vault lock closes the database pools and forgets the database list.
func TestFUG316LockClosesTheDatabasePools(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	saved := f.extraConn(2)
	key := f.openWithCache(&saved)
	f.vault.Lock()
	f.assertConnClosed(key)
	if _, ok := f.svc.dbNames.get(saved.ID, f.clk.Now()); ok {
		t.Fatal("the database list survived the lock")
	}
}

// FUG-316: the idle close applies to an extra pool like to the main one.
func TestFUG316ExtraPoolClosesWhenIdle(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	saved := f.extraConn(2)
	l, err := f.acquireDB(saved.ID, dbOne)
	if err != nil {
		t.Fatal(err)
	}
	l.Release()
	f.barrier()
	f.clk.Advance(PoolIdleTimeout + time.Second)
	awaitClosed(t, f.driver.handle(1))
}

// FUG-316: a Save between the check of a name and the pool's open is not
// trusted: a pinned database, or a server that no longer lists the name, makes
// the open fail and leaves no pool behind.
func TestFUG316SaveBetweenCheckAndOpenIsRefused(t *testing.T) {
	t.Parallel()
	t.Run("pinned database", func(t *testing.T) {
		t.Parallel()
		f := newFixture(t)
		saved := f.extraConn(2)
		conn, err := f.svc.Get(t.Context(), saved.ID, "")
		if err != nil {
			t.Fatal(err)
		}
		key, err := f.svc.resolveDatabase(t.Context(), &conn, "", dbOne)
		if err != nil {
			t.Fatal(err)
		}
		pinned := saved
		pinned.Database = testDB
		f.saveWithPassword(&pinned)
		_, err = f.svc.acquirePool(t.Context(), key, "")
		wantCode(t, err, errcode.InvalidArgument)
	})
	t.Run("server no longer lists the name", func(t *testing.T) {
		t.Parallel()
		f := newFixture(t)
		saved := f.extraConn(2)
		conn, err := f.svc.Get(t.Context(), saved.ID, "")
		if err != nil {
			t.Fatal(err)
		}
		key, err := f.svc.resolveDatabase(t.Context(), &conn, "", dbOne)
		if err != nil {
			t.Fatal(err)
		}
		f.driver.mu.Lock()
		f.driver.dbs = []string{dbZero}
		f.driver.mu.Unlock()
		_, err = f.svc.acquirePool(t.Context(), key, "")
		wantCode(t, err, errcode.InvalidArgument)
		last := f.driver.handle(f.driver.opened() - 1)
		awaitClosed(t, last)
	})
}

// FUG-316: nextval and setval are refused as whole words only.
func TestFUG316SequenceWriteIsMatchedByWord(t *testing.T) {
	t.Parallel()
	for filter, want := range map[string]bool{
		"nextval('s') > 0": true, "NEXTVAL ('s')": true, `"setval"('s', 1)`: true, "pg_catalog.nextval('s')": true,
		"nextval_count > 1": false, "my_setval = 2": false, "id = 1": false,
	} {
		if got := namesSequenceWrite(filter); got != want {
			t.Errorf("namesSequenceWrite(%q) = %v, want %v", filter, got, want)
		}
	}
}
