package database

import (
	"sync"
	"testing"
)

// FUG-305: a statement of unknown kind that may change the database (DO, CALL,
// EXECUTE) tells the invalidation hook; a session-scoped one (COMMIT, SET) does
// not, so a transaction does not drop the cache at every step.
func TestUnknownKindInvalidatesOnlyWhenItMayMutate(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	var mu sync.Mutex
	calls := 0
	f.opts.OnDDLFinished = func(string) {
		mu.Lock()
		defer mu.Unlock()
		calls++
	}
	f.svc = f.build()
	sess := f.openSession(f.sessionConn("a").ID)
	for _, tc := range []struct {
		sql  string
		want bool
	}{
		{"COMMIT", false},
		{"SET search_path = public", false},
		{"BEGIN", false},
		{"SAVEPOINT fug305", false},
		{"DO $$ BEGIN NULL; END $$", true},
		{"CALL fug305()", true},
		{"EXECUTE s", true},
	} {
		mu.Lock()
		before := calls
		mu.Unlock()
		f.run(sess.ID, tc.sql)
		mu.Lock()
		got := calls > before
		mu.Unlock()
		if got != tc.want {
			t.Errorf("%q: invalidated = %v, want %v", tc.sql, got, tc.want)
		}
	}
}
