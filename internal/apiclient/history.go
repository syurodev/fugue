package apiclient

import (
	"bytes"
	"compress/gzip"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"io"
	"strconv"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vault"
)

// Retention and size limits of the sealed API client history (api-client.mdx AC-13, §14).
const (
	HistoryMaxAge       = 30 * 24 * time.Hour
	HistoryMaxEntries   = 2000
	MaxHistoryBodyBytes = 1 << 20 // 1 MiB
	MaxHistoryList      = 500

	HistoryOutcomeDone     = "done"
	HistoryOutcomeError    = "error"
	HistoryOutcomeCanceled = "canceled"

	historyType   = "apiclient_history"
	historyKeyID  = "v1"
	historyBudget = 10 * time.Second
)

// HistorySummary holds the plain metadata of one recorded exchange.
// It is readable while the vault is locked.
type HistorySummary struct {
	HistoryID     string
	WorkspaceID   string
	RequestID     string
	RequestName   string
	Protocol      string
	Method        string
	DisplayURL    string
	EnvName       string
	EnvLabel      string
	StatusCode    int
	Outcome       string
	StartedAt     time.Time
	DurationMs    int64
	BytesSent     int64
	BytesReceived int64
}

// HistoryEntry is one unsealed exchange history record.
type HistoryEntry struct {
	Summary               HistorySummary
	RequestPath           string
	Request               Request
	StatusText            string
	RequestHeaders        []KeyValue
	ResponseHeaders       []KeyValue
	ResponseBody          []byte
	ResponseBodyTruncated bool
	Timings               PhaseTimings
	RedirectChain         []RedirectHop
	ErrorCode             string
	ErrorPhase            string
	ErrorMessage          string
	InsecureTLS           bool
	MetadataAddress       bool
	SavedToFile           bool
	SavedPath             string
}

// HistoryListing is one page of history summaries.
type HistoryListing struct {
	Entries []HistorySummary
	HasMore bool
}

type historyRequest struct {
	Schema      int           `json:"schema"`
	ID          string        `json:"id,omitempty"`
	Name        string        `json:"name,omitempty"`
	Description string        `json:"description,omitempty"`
	Protocol    string        `json:"protocol"`
	HTTP        *HTTPTarget   `json:"http,omitempty"`
	Auth        *Auth         `json:"auth,omitempty"`
	Extract     []ExtractRule `json:"extract,omitempty"`
	Assert      []AssertRule  `json:"assert,omitempty"`
	Variables   []Variable    `json:"variables,omitempty"`
}

type historyBody struct {
	RequestPath           string         `json:"request_path,omitempty"`
	Request               historyRequest `json:"request"`
	StatusText            string         `json:"status_text,omitempty"`
	RequestHeaders        []KeyValue     `json:"request_headers,omitempty"`
	ResponseHeaders       []KeyValue     `json:"response_headers,omitempty"`
	ResponseBody          []byte         `json:"response_body,omitempty"`
	ResponseBodyTruncated bool           `json:"response_body_truncated,omitempty"`
	Timings               PhaseTimings   `json:"timings,omitempty"`
	RedirectChain         []RedirectHop  `json:"redirect_chain,omitempty"`
	ErrorCode             string         `json:"error_code,omitempty"`
	ErrorPhase            string         `json:"error_phase,omitempty"`
	ErrorMessage          string         `json:"error_message,omitempty"`
	InsecureTLS           bool           `json:"insecure_tls,omitempty"`
	MetadataAddress       bool           `json:"metadata_address,omitempty"`
	SavedToFile           bool           `json:"saved_to_file,omitempty"`
	SavedPath             string         `json:"saved_path,omitempty"`
}

func historyBinding(workspaceID, historyID string) vault.RecordBinding {
	return vault.RecordBinding{
		RecordType: historyType + ":" + strconv.Itoa(len(workspaceID)) + ":" + workspaceID,
		RecordID:   historyID,
		KeyID:      historyKeyID,
	}
}

// ListHistory returns plain history metadata for workspaceID, newest first.
// It works while the vault is locked without opening sealed_body.
func (s *Service) ListHistory(ctx context.Context, workspaceID string, limit, offset int) (HistoryListing, error) {
	if strings.TrimSpace(workspaceID) == "" {
		return HistoryListing{}, errcode.New(errcode.APIClientInvalid, "workspace_id is required")
	}
	if s.db == nil {
		return HistoryListing{}, errcode.New(errcode.Unavailable, "history store is unavailable")
	}
	if limit <= 0 || limit > MaxHistoryList {
		limit = MaxHistoryList
	}
	if offset < 0 {
		offset = 0
	}
	if err := pruneHistory(ctx, s.db, workspaceID, s.clk.Now()); err != nil {
		return HistoryListing{}, err
	}
	const q = `SELECT history_id, workspace_id, request_id, request_name, protocol, method,
		display_url, env_name, env_label, status_code, outcome, started_at,
		duration_ms, bytes_sent, bytes_received
		FROM apiclient_history
		WHERE workspace_id = ?
		ORDER BY started_at DESC, history_id DESC
		LIMIT ? OFFSET ?`
	rows, err := s.db.QueryContext(ctx, q, workspaceID, limit+1, offset)
	if err != nil {
		return HistoryListing{}, errcode.Wrap(errcode.Internal, "list apiclient history", err)
	}
	defer s.closeRows(ctx, rows)

	entries, hasMore, err := scanHistorySummaries(rows, limit)
	if err != nil {
		return HistoryListing{}, err
	}
	return HistoryListing{Entries: entries, HasMore: hasMore}, nil
}

func scanHistorySummaries(rows *sql.Rows, limit int) ([]HistorySummary, bool, error) {
	entries := make([]HistorySummary, 0)
	hasMore := false
	for rows.Next() {
		if len(entries) == limit {
			hasMore = true
			break
		}
		var (
			item    HistorySummary
			startMS int64
		)
		if err := rows.Scan(
			&item.HistoryID, &item.WorkspaceID, &item.RequestID, &item.RequestName,
			&item.Protocol, &item.Method, &item.DisplayURL, &item.EnvName, &item.EnvLabel,
			&item.StatusCode, &item.Outcome, &startMS, &item.DurationMs, &item.BytesSent, &item.BytesReceived,
		); err != nil {
			return nil, false, errcode.Wrap(errcode.Internal, "scan apiclient history", err)
		}
		item.StartedAt = time.UnixMilli(startMS).UTC()
		entries = append(entries, item)
	}
	if err := rows.Err(); err != nil {
		return nil, false, errcode.Wrap(errcode.Internal, "iterate apiclient history", err)
	}
	return entries, hasMore, nil
}

// GetHistoryEntry unseals and returns a single history entry for workspaceID.
// Fails closed with APIClientVaultLocked when the vault is locked.
func (s *Service) GetHistoryEntry(ctx context.Context, workspaceID, historyID string) (HistoryEntry, error) {
	if strings.TrimSpace(workspaceID) == "" || strings.TrimSpace(historyID) == "" {
		return HistoryEntry{}, errcode.New(errcode.APIClientInvalid, "workspace_id and history_id are required")
	}
	if s.db == nil {
		return HistoryEntry{}, errcode.New(errcode.Unavailable, "history store is unavailable")
	}
	if s.vault == nil || s.vault.Snapshot().State != vault.StateUnlocked {
		return HistoryEntry{}, errcode.New(errcode.APIClientVaultLocked, "vault is locked")
	}
	const q = `SELECT request_id, request_name, protocol, method, display_url, env_name, env_label,
		status_code, outcome, started_at, duration_ms, bytes_sent, bytes_received, sealed_body
		FROM apiclient_history
		WHERE workspace_id = ? AND history_id = ?`
	var (
		sum     HistorySummary
		startMS int64
		sealed  []byte
	)
	sum.HistoryID = historyID
	sum.WorkspaceID = workspaceID
	err := s.db.QueryRowContext(ctx, q, workspaceID, historyID).Scan(
		&sum.RequestID, &sum.RequestName, &sum.Protocol, &sum.Method, &sum.DisplayURL,
		&sum.EnvName, &sum.EnvLabel, &sum.StatusCode, &sum.Outcome, &startMS,
		&sum.DurationMs, &sum.BytesSent, &sum.BytesReceived, &sealed,
	)
	if errors.Is(err, sql.ErrNoRows) {
		return HistoryEntry{}, errcode.New(errcode.APIClientNotFound, "history entry not found")
	}
	if err != nil {
		return HistoryEntry{}, errcode.Wrap(errcode.Internal, "read apiclient history", err)
	}
	sum.StartedAt = time.UnixMilli(startMS).UTC()
	return s.openHistoryEntry(&sum, sealed)
}

func (s *Service) openHistoryEntry(sum *HistorySummary, sealed []byte) (HistoryEntry, error) {
	plain, err := s.vault.OpenRecord(historyBinding(sum.WorkspaceID, sum.HistoryID), sealed)
	if err != nil {
		if errors.Is(err, vault.ErrLocked) {
			return HistoryEntry{}, errcode.New(errcode.APIClientVaultLocked, "vault is locked")
		}
		return HistoryEntry{}, errcode.Wrap(errcode.CodeOf(err), "open apiclient history", err)
	}
	defer clear(plain)

	jsonBytes, err := gunzipIfCompressed(plain)
	if err != nil {
		return HistoryEntry{}, err
	}
	defer clear(jsonBytes)

	var body historyBody
	if err := json.Unmarshal(jsonBytes, &body); err != nil {
		return HistoryEntry{}, errcode.Wrap(errcode.Internal, "decode apiclient history", err)
	}
	req := Request{
		Schema:      body.Request.Schema,
		ID:          body.Request.ID,
		Name:        body.Request.Name,
		Description: body.Request.Description,
		Protocol:    body.Request.Protocol,
		Auth:        body.Request.Auth,
		Extract:     body.Request.Extract,
		Assert:      body.Request.Assert,
		Variables:   body.Request.Variables,
	}
	if body.Request.HTTP != nil {
		req.Target = body.Request.HTTP
	}
	return HistoryEntry{
		Summary:               *sum,
		RequestPath:           body.RequestPath,
		Request:               req,
		StatusText:            body.StatusText,
		RequestHeaders:        body.RequestHeaders,
		ResponseHeaders:       body.ResponseHeaders,
		ResponseBody:          body.ResponseBody,
		ResponseBodyTruncated: body.ResponseBodyTruncated,
		Timings:               body.Timings,
		RedirectChain:         body.RedirectChain,
		ErrorCode:             body.ErrorCode,
		ErrorPhase:            body.ErrorPhase,
		ErrorMessage:          body.ErrorMessage,
		InsecureTLS:           body.InsecureTLS,
		MetadataAddress:       body.MetadataAddress,
		SavedToFile:           body.SavedToFile,
		SavedPath:             body.SavedPath,
	}, nil
}

// ClearHistory deletes all history entries for workspaceID and returns the count.
// Requires the vault to be unlocked.
func (s *Service) ClearHistory(ctx context.Context, workspaceID string) (int64, error) {
	if strings.TrimSpace(workspaceID) == "" {
		return 0, errcode.New(errcode.APIClientInvalid, "workspace_id is required")
	}
	if s.db == nil {
		return 0, errcode.New(errcode.Unavailable, "history store is unavailable")
	}
	if s.vault == nil || s.vault.Snapshot().State != vault.StateUnlocked {
		return 0, errcode.New(errcode.APIClientVaultLocked, "vault is locked")
	}
	res, err := s.db.ExecContext(ctx, `DELETE FROM apiclient_history WHERE workspace_id = ?`, workspaceID)
	if err != nil {
		return 0, errcode.Wrap(errcode.Internal, "clear apiclient history", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return 0, errcode.Wrap(errcode.Internal, "count cleared apiclient history", err)
	}
	return n, nil
}

func gunzipIfCompressed(data []byte) ([]byte, error) {
	if len(data) < 2 || data[0] != 0x1f || data[1] != 0x8b {
		return data, nil
	}
	zr, err := gzip.NewReader(bytes.NewReader(data))
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "decompress apiclient history", err)
	}
	out, err := io.ReadAll(io.LimitReader(zr, 2<<20))
	if closeErr := zr.Close(); closeErr != nil && err == nil {
		err = closeErr
	}
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "read decompressed apiclient history", err)
	}
	return out, nil
}

func (s *Service) closeRows(ctx context.Context, rows *sql.Rows) {
	if err := rows.Close(); err != nil {
		s.logger.WarnContext(ctx, "close apiclient history rows failed", "code", string(errcode.CodeOf(err)))
	}
}

func (s *Service) rollback(ctx context.Context, tx *sql.Tx) {
	if err := tx.Rollback(); err != nil && !errors.Is(err, sql.ErrTxDone) {
		s.logger.WarnContext(ctx, "rollback apiclient history failed", "code", string(errcode.CodeOf(err)))
	}
}
