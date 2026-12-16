package apiclient

import (
	"context"
	"database/sql"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// HistoryPruneEvery is how often workspace history retention runs even when
// nothing new is recorded.
const HistoryPruneEvery = 24 * time.Hour

type sqlQueryer interface {
	ExecContext(ctx context.Context, query string, args ...any) (sql.Result, error)
}

// pruneHistory removes entries older than 30 days and those beyond the newest
// 2,000 of a workspace.
func pruneHistory(ctx context.Context, q sqlQueryer, workspaceID string, now time.Time) error {
	_, err := q.ExecContext(ctx, `DELETE FROM apiclient_history WHERE workspace_id = ? AND (started_at < ?
		OR (started_at, history_id) < (SELECT started_at, history_id FROM apiclient_history WHERE workspace_id = ?
			ORDER BY started_at DESC, history_id DESC LIMIT 1 OFFSET ?))`,
		workspaceID, now.Add(-HistoryMaxAge).UnixMilli(), workspaceID, HistoryMaxEntries-1)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "prune apiclient history", err)
	}
	return nil
}

func (s *Service) pruneAllHistory(ctx context.Context, now time.Time) {
	if err := s.pruneAll(ctx, now); err != nil && ctx.Err() == nil {
		s.logger.WarnContext(ctx, "prune apiclient history failed", "code", string(errcode.CodeOf(err)))
	}
}

func (s *Service) pruneAll(ctx context.Context, now time.Time) error {
	if _, err := s.db.ExecContext(ctx, `DELETE FROM apiclient_history WHERE started_at < ?`, now.Add(-HistoryMaxAge).UnixMilli()); err != nil {
		return errcode.Wrap(errcode.Internal, "prune old apiclient history", err)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT workspace_id FROM apiclient_history GROUP BY workspace_id HAVING COUNT(*) > ?`, HistoryMaxEntries)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "find long apiclient history", err)
	}
	var ids []string
	for rows.Next() {
		var id string
		if scanErr := rows.Scan(&id); scanErr != nil {
			s.closeRows(ctx, rows)
			return errcode.Wrap(errcode.Internal, "scan apiclient history workspace", scanErr)
		}
		ids = append(ids, id)
	}
	iterErr := rows.Err()
	s.closeRows(ctx, rows)
	if iterErr != nil {
		return errcode.Wrap(errcode.Internal, "iterate apiclient history workspaces", iterErr)
	}
	for _, id := range ids {
		if err := pruneHistory(ctx, s.db, id, now); err != nil {
			return err
		}
	}
	return nil
}

func (s *Service) startHistoryRetention() {
	timer := s.clk.NewTimer(HistoryPruneEvery)
	now := s.clk.Now()
	task := s.goTask("apiclient.history-retention", func(ctx context.Context) error {
		defer timer.Stop()
		s.pruneAllHistory(ctx, now)
		for {
			select {
			case fired := <-timer.C():
				s.pruneAllHistory(ctx, fired)
				timer.Reset(HistoryPruneEvery)
			case <-s.stopped:
				return nil
			case <-ctx.Done():
				return nil
			}
		}
	})
	if task == nil {
		timer.Stop()
		return
	}
	s.retentionMu.Lock()
	s.retentionTasks = append(s.retentionTasks, task)
	s.retentionMu.Unlock()
}

func (s *Service) pruneOnUnlock() {
	now := s.clk.Now()
	task := s.goTask("apiclient.history-retention-unlock", func(ctx context.Context) error {
		s.pruneAllHistory(ctx, now)
		return nil
	})
	if task == nil {
		return
	}
	s.retentionMu.Lock()
	s.retentionTasks = append(s.retentionTasks, task)
	s.retentionMu.Unlock()
}
