package vendorstore

import (
	"path/filepath"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/storage"
)

// TestChannelKindsMigrationKeepsRowsAndGuards covers the table rebuild that
// admits the feed kinds: existing lines survive with their numbers, the new
// kinds insert, an unknown kind is still refused, and the append-only and
// contiguity triggers are back.
func TestChannelKindsMigrationKeepsRowsAndGuards(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	db, err := storage.Open(ctx, filepath.Join(t.TempDir(), "old.db"))
	requireNoError(t, err)
	t.Cleanup(func() { requireNoError(t, db.Close()) })
	clk := clock.NewFake(time.Date(2026, 12, 2, 0, 0, 0, 0, time.UTC))
	migrations, err := storage.Migrations()
	requireNoError(t, err)
	last := len(migrations) - 1
	if migrations[last].Name == "" || last < 1 {
		t.Fatal("channel kinds migration missing")
	}
	requireNoError(t, storage.RunMigrations(ctx, db, clk, migrations[:last]))
	for _, query := range []string{
		`INSERT INTO team_records(team_id,workspace_id,state,created_at,updated_at) VALUES ('t','w','active',1,1)`,
		`INSERT INTO team_channel_messages(team_id,channel_seq,kind,sender_kind,source_seq,bytes,created_at) VALUES ('t',1,'failed','agent',1,0,1)`,
	} {
		_, err = db.ExecContext(ctx, query)
		requireNoError(t, err)
	}
	requireNoError(t, storage.Migrate(ctx, db, clk))

	var kind string
	requireNoError(t, db.QueryRowContext(ctx, `SELECT kind FROM team_channel_messages WHERE team_id='t' AND channel_seq=1`).Scan(&kind))
	if kind != ChannelKindFailed {
		t.Fatalf("migrated kind = %q, want failed", kind)
	}
	insert := `INSERT INTO team_channel_messages(team_id,channel_seq,kind,sender_kind,source_seq,bytes,created_at) VALUES ('t',?,?,'agent',1,0,1)`
	for i, newKind := range []string{ChannelKindError, ChannelKindRateLimit, ChannelKindRetry, ChannelKindToolCall} {
		_, err = db.ExecContext(ctx, insert, i+2, newKind)
		if err != nil {
			t.Fatalf("insert %s line: %v", newKind, err)
		}
	}
	if _, err = db.ExecContext(ctx, insert, 6, "bogus"); err == nil {
		t.Fatal("an unknown kind was accepted")
	}
	if _, err = db.ExecContext(ctx, insert, 9, ChannelKindError); err == nil {
		t.Fatal("a non-contiguous channel_seq was accepted")
	}
	if _, err = db.ExecContext(ctx, `DELETE FROM team_channel_messages WHERE team_id='t'`); err == nil {
		t.Fatal("the append-only delete trigger is missing")
	}
}
