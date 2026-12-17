package apiclient

import (
	"context"
	"database/sql"
	"slices"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

// HistoryPruneEvery is how often workspace history retention runs even when
// nothing new is recorded.
const HistoryPruneEvery = 24 * time.Hour

type sqlQueryer interface {
	ExecContext(ctx context.Context, query string, args ...any) (sql.Result, error)
}

// pruneHistory removes entries older than 30 days and those beyond the newest
// 2,000 of a workspace, using the (workspace_id, started_at, history_id) index.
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
	rows, err := s.db.QueryContext(ctx, `SELECT DISTINCT workspace_id FROM apiclient_history`)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "list apiclient history workspaces", err)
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
	started := s.spawnRetentionTask("apiclient.history-retention", func(ctx context.Context) error {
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
	if !started {
		timer.Stop()
	}
}

func (s *Service) pruneOnUnlock() {
	now := s.clk.Now()
	s.spawnRetentionTask("apiclient.history-retention-unlock", func(ctx context.Context) error {
		s.pruneAllHistory(ctx, now)
		return nil
	})
}

func (s *Service) spawnRetentionTask(name string, fn func(context.Context) error) bool {
	s.retentionMu.Lock()
	defer s.retentionMu.Unlock()
	if s.isStopped {
		return false
	}
	done := make(chan *supervise.Task, 1)
	task := s.goTask(name, func(ctx context.Context) error {
		defer func() {
			if t := <-done; t != nil {
				s.removeRetentionTask(t)
			}
		}()
		return fn(ctx)
	})
	done <- task
	if task == nil {
		return false
	}
	s.retentionTasks = append(s.retentionTasks, task)
	return true
}

func (s *Service) removeRetentionTask(task *supervise.Task) {
	if task == nil {
		return
	}
	s.retentionMu.Lock()
	defer s.retentionMu.Unlock()
	if idx := slices.Index(s.retentionTasks, task); idx >= 0 {
		s.retentionTasks = slices.Delete(s.retentionTasks, idx, idx+1)
	}
}
