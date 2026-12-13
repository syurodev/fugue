package database

import (
	"context"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// HistoryPruneEvery is how often the retention of every connection's history is
// applied even when nothing is written.
const HistoryPruneEvery = 24 * time.Hour

// pruneAllHistory applies the retention of DB-16 to every connection: entries
// older than 30 days, then those beyond the newest 10,000 of a connection. It
// reads only the plain columns, so it needs no vault. A failure is logged by
// code.
func (s *Service) pruneAllHistory(ctx context.Context, now time.Time) {
	if err := s.pruneAll(ctx, now); err != nil && ctx.Err() == nil {
		s.log.WarnContext(ctx, "prune database history failed", "code", string(errcode.CodeOf(err)))
	}
}

func (s *Service) pruneAll(ctx context.Context, now time.Time) error {
	if _, err := s.db.ExecContext(ctx, `DELETE FROM database_history WHERE started_at < ?`, now.Add(-HistoryMaxAge).UnixMilli()); err != nil {
		return errcode.Wrap(errcode.Internal, "prune old database history", err)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT connection_id FROM database_history GROUP BY connection_id HAVING COUNT(*) > ?`, HistoryMaxEntries)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "find long database history", err)
	}
	var ids []string
	for rows.Next() {
		var id string
		if scanErr := rows.Scan(&id); scanErr != nil {
			s.closeRows(ctx, rows)
			return errcode.Wrap(errcode.Internal, "scan database history owner", scanErr)
		}
		ids = append(ids, id)
	}
	iterErr := rows.Err()
	s.closeRows(ctx, rows)
	if iterErr != nil {
		return errcode.Wrap(errcode.Internal, "iterate database history owners", iterErr)
	}
	for _, id := range ids {
		if err := pruneHistory(ctx, s.db, id, now); err != nil {
			return err
		}
	}
	return nil
}

// startHistoryRetention prunes now, and then once a day on the injected clock
// until the service closes. The timer exists before the task starts, so a test on
// the fake clock cannot advance past it.
func (s *Service) startHistoryRetention() {
	// The times come from the caller and from the timer, never from a clock read
	// in the background.
	timer := s.clk.NewTimer(HistoryPruneEvery)
	now := s.clk.Now()
	started := s.sessions.spawn(s, "database.history-retention", func(ctx context.Context) {
		defer timer.Stop()
		s.pruneAllHistory(ctx, now)
		for {
			select {
			case fired := <-timer.C():
				s.pruneAllHistory(ctx, fired)
				timer.Reset(HistoryPruneEvery)
			case <-s.stopped:
				return
			case <-ctx.Done():
				return
			}
		}
	})
	if !started {
		timer.Stop()
	}
}

// pruneOnUnlock prunes every connection's history in the background; the vault's
// unlock guard calls it and must not block.
func (s *Service) pruneOnUnlock() {
	now := s.clk.Now()
	s.sessions.spawn(s, "database.history-retention-unlock", func(ctx context.Context) { s.pruneAllHistory(ctx, now) })
}
