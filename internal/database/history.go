package database

import (
	"context"
	"database/sql"
	"encoding/json"
	"strconv"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/secrets"
	"github.com/syurodev/fugue/internal/vault"
)

// Retention and limits of the query history (DB-16).
const (
	// HistoryMaxAge and HistoryMaxEntries bound the history of one connection;
	// whichever is reached first prunes.
	HistoryMaxAge     = 30 * 24 * time.Hour
	HistoryMaxEntries = 10000
	// MaxHistorySQLBytes cuts the statement kept in an entry.
	MaxHistorySQLBytes = 32 * 1024
	// MaxHistoryList is the most entries a list returns.
	MaxHistoryList = 500
	historyType    = "database_history"
	historyBudget  = 10 * time.Second
)

// HistoryEntry is one run of one statement.
type HistoryEntry struct {
	ID           string
	ConnectionID string
	SQL          string
	// SQLTruncated says SQL is the first 32 KiB of the statement.
	SQLTruncated bool
	// Redacted says secrets in the statement were replaced before it was stored.
	Redacted  bool
	StartedAt time.Time
	Duration  time.Duration
	Rows      int64
	ErrorCode string
	Source    HistorySource
}

// historyBody is the sealed part of an entry.
type historyBody struct {
	SQL        string        `json:"sql"`
	Truncated  bool          `json:"truncated,omitempty"`
	Redacted   bool          `json:"redacted,omitempty"`
	DurationMS int64         `json:"duration_ms"`
	Rows       int64         `json:"rows"`
	ErrorCode  string        `json:"error_code,omitempty"`
	Source     HistorySource `json:"source"`
}

// looksSecret says the text of a literal holds something the secret scanner
// recognises (CS-08).
func looksSecret(text string) bool { return len(secrets.Find(text)) > 0 }

func historyBinding(connID, id string) vault.RecordBinding {
	return vault.RecordBinding{RecordType: historyType + ":" + strconv.Itoa(len(connID)) + ":" + connID, RecordID: id, KeyID: recordKeyID}
}

// record writes the history entry of a statement and prunes the connection's
// history. A failure is logged by code only: it must not fail the statement,
// and the SQL never goes to a log.
func (s *Service) record(ctx context.Context, c *Connection, sqlText string, started time.Time, dur time.Duration, rows int64, e *StatementError, source HistorySource) {
	if source == "" {
		source = SourceUser
	}
	ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), historyBudget)
	defer cancel()
	// Secrets never reach the sealed record: the statement is redacted first.
	text, redacted := classify.Redact(sqlText, kindDialect(c.Engine), looksSecret)
	body := historyBody{SQL: text, Redacted: redacted, DurationMS: dur.Milliseconds(), Rows: rows, Source: source}
	if len(body.SQL) > MaxHistorySQLBytes {
		body.SQL, body.Truncated = strings.ToValidUTF8(body.SQL[:MaxHistorySQLBytes], ""), true
	}
	if e != nil {
		body.ErrorCode = string(e.Code)
	}
	if err := s.insertHistory(ctx, c.ID, started, &body); err != nil {
		s.log.WarnContext(ctx, "record database history failed", "code", string(errcode.CodeOf(err)))
	}
}

func (s *Service) insertHistory(ctx context.Context, connID string, started time.Time, body *historyBody) error {
	id, err := s.ids.NewID()
	if err != nil {
		return errcode.Wrap(errcode.Internal, "create a history id", err)
	}
	plain, err := json.Marshal(body)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "encode database history", err)
	}
	defer clear(plain)
	// Sealing needs the vault, so it runs before any transaction opens.
	sealed, err := s.vault.SealRecord(historyBinding(connID, id), plain)
	if err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "seal database history", err)
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "begin database history", err)
	}
	defer s.rollback(ctx, tx)
	if _, err := tx.ExecContext(ctx, `INSERT INTO database_history (history_id, connection_id, started_at, key_id, sealed_body) VALUES (?, ?, ?, ?, ?)`,
		id, connID, started.UnixMilli(), recordKeyID, sealed); err != nil {
		return errcode.Wrap(errcode.Internal, "insert database history", err)
	}
	if err := pruneHistory(ctx, tx, connID, s.clk.Now()); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return errcode.Wrap(errcode.Internal, "commit database history", err)
	}
	return nil
}

// pruneHistory removes the entries older than 30 days and those beyond the newest
// 10,000 of a connection.
func pruneHistory(ctx context.Context, q queryer, connID string, now time.Time) error {
	// The newest-N cut is one boundary row found on the index and a range delete
	// below it; no row is probed against a materialised id list. A connection with
	// at most N entries has no boundary row, so the comparison is NULL and only the
	// age rule applies.
	_, err := q.ExecContext(ctx, `DELETE FROM database_history WHERE connection_id = ? AND (started_at < ?
			OR (started_at, history_id) < (SELECT started_at, history_id FROM database_history WHERE connection_id = ?
				ORDER BY started_at DESC, history_id DESC LIMIT 1 OFFSET ?))`,
		connID, now.Add(-HistoryMaxAge).UnixMilli(), connID, HistoryMaxEntries-1)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "prune database history", err)
	}
	return nil
}

// ListHistory returns the newest entries of a connection, newest first, whose
// SQL contains search (case-insensitive; empty matches all), at most limit.
func (s *Service) ListHistory(ctx context.Context, connID, workspaceID, search string, limit int) ([]HistoryEntry, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return nil, err
	}
	if _, err := loadVisible(ctx, s.db, connID, workspaceID); err != nil {
		return nil, err
	}
	if limit <= 0 || limit > MaxHistoryList {
		limit = MaxHistoryList
	}
	if err := pruneHistory(ctx, s.db, connID, s.clk.Now()); err != nil {
		return nil, err
	}
	rows, err := s.db.QueryContext(ctx, `SELECT history_id, started_at, sealed_body FROM database_history WHERE connection_id = ?
		ORDER BY started_at DESC, history_id DESC LIMIT ?`, connID, HistoryMaxEntries)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "list database history", err)
	}
	defer s.closeRows(ctx, rows)
	out, err := s.readHistory(rows, connID, strings.ToLower(search), limit)
	if err != nil {
		return nil, err
	}
	if err := rows.Err(); err != nil {
		return nil, errcode.Wrap(errcode.Internal, "iterate database history", err)
	}
	return out, nil
}

// readHistory opens the entries of rows in order and keeps those whose SQL holds
// needle, until limit entries are kept.
func (s *Service) readHistory(rows *sql.Rows, connID, needle string, limit int) ([]HistoryEntry, error) {
	out := []HistoryEntry{}
	for rows.Next() && len(out) < limit {
		var (
			id      string
			startMS int64
			sealed  []byte
		)
		if err := rows.Scan(&id, &startMS, &sealed); err != nil {
			return nil, errcode.Wrap(errcode.Internal, "scan database history", err)
		}
		entry, err := s.openHistory(connID, id, startMS, sealed)
		if err != nil {
			return nil, err
		}
		if needle == "" || strings.Contains(strings.ToLower(entry.SQL), needle) {
			out = append(out, entry)
		}
	}
	return out, nil
}

func (s *Service) openHistory(connID, id string, startMS int64, sealed []byte) (HistoryEntry, error) {
	plain, err := s.vault.OpenRecord(historyBinding(connID, id), sealed)
	if err != nil {
		return HistoryEntry{}, errcode.Wrap(errcode.CodeOf(err), "open database history", err)
	}
	defer clear(plain)
	var b historyBody
	if err := json.Unmarshal(plain, &b); err != nil {
		return HistoryEntry{}, errcode.Wrap(errcode.Internal, "decode database history", err)
	}
	return HistoryEntry{
		ID: id, ConnectionID: connID, SQL: b.SQL, SQLTruncated: b.Truncated, Redacted: b.Redacted, StartedAt: time.UnixMilli(startMS).UTC(),
		Duration: time.Duration(b.DurationMS) * time.Millisecond, Rows: b.Rows, ErrorCode: b.ErrorCode, Source: b.Source,
	}, nil
}

// ClearHistory deletes every history entry of a connection and returns how many.
func (s *Service) ClearHistory(ctx context.Context, connID, workspaceID string) (int64, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return 0, err
	}
	if _, err := loadVisible(ctx, s.db, connID, workspaceID); err != nil {
		return 0, err
	}
	res, err := s.db.ExecContext(ctx, `DELETE FROM database_history WHERE connection_id = ?`, connID)
	if err != nil {
		return 0, errcode.Wrap(errcode.Internal, "clear database history", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return 0, errcode.Wrap(errcode.Internal, "count cleared database history", err)
	}
	return n, nil
}
