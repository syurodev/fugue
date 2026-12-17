package apiclient

import (
	"bytes"
	"compress/gzip"
	"context"
	"database/sql"
	"encoding/base64"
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
	HistoryMaxAge               = 30 * 24 * time.Hour
	HistoryMaxEntries           = 2000
	MaxHistoryRequestBodyBytes  = 256 * 1024
	MaxHistoryBodyBytes         = 1 << 20 // 1 MiB
	MaxHistoryUncompressedBytes = 2 << 20 // 2 MiB
	MaxHistoryList              = 500
	MaxHistoryDisplayURLBytes   = 2048
	MaxHistoryRequestNameBytes  = 256

	HistoryOutcomeDone     = "done"
	HistoryOutcomeError    = "error"
	HistoryOutcomeCanceled = "canceled"

	historyType        = "apiclient_history"
	historySummaryType = "apiclient_history_summary"
	historyKeyID       = "v1"
	historyBudget      = 10 * time.Second
)

// HistorySummary holds one recorded exchange's list row. Plain columns (time,
// outcome, method, status, duration, sizes) are always present; sensitive
// details (URL, request name/path/id, env, error code) are unsealed from
// sealed_summary when the vault is unlocked and omitted with DetailsSealed=true
// when locked.
type HistorySummary struct {
	HistoryID     string
	WorkspaceID   string
	RequestID     string
	RequestName   string
	RequestPath   string
	Protocol      string
	Method        string
	DisplayURL    string
	EnvName       string
	EnvLabel      string
	StatusCode    int
	Outcome       string
	ErrorCode     string
	StartedAt     time.Time
	DurationMs    int64
	BytesSent     int64
	BytesReceived int64
	DetailsSealed bool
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
	RequestBodyTruncated  bool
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

type historySummaryBody struct {
	RequestID   string `json:"request_id,omitempty"`
	RequestName string `json:"request_name,omitempty"`
	RequestPath string `json:"request_path,omitempty"`
	Protocol    string `json:"protocol,omitempty"`
	DisplayURL  string `json:"display_url,omitempty"`
	EnvName     string `json:"env_name,omitempty"`
	EnvLabel    string `json:"env_label,omitempty"`
	ErrorCode   string `json:"error_code,omitempty"`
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
	ResponseBody          string         `json:"response_body,omitempty"`
	ResponseBodyBase64    string         `json:"response_body_b64,omitempty"`
	ResponseBodyTruncated bool           `json:"response_body_truncated,omitempty"`
	RequestBodyTruncated  bool           `json:"request_body_truncated,omitempty"`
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

func historySummaryBinding(workspaceID, historyID string) vault.RecordBinding {
	return vault.RecordBinding{
		RecordType: historySummaryType + ":" + strconv.Itoa(len(workspaceID)) + ":" + workspaceID,
		RecordID:   historyID,
		KeyID:      historyKeyID,
	}
}

// ListHistory returns history summaries for workspaceID, newest first.
// While the vault is locked, plain columns (time, outcome, method, status,
// duration, sizes) are returned with DetailsSealed=true; sealed_body is never
// opened by ListHistory.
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
	const q = `SELECT history_id, workspace_id, started_at, outcome, method, status_code,
		duration_ms, bytes_sent, bytes_received, sealed_summary
		FROM apiclient_history
		WHERE workspace_id = ?
		ORDER BY started_at DESC, history_id DESC
		LIMIT ? OFFSET ?`
	rows, err := s.db.QueryContext(ctx, q, workspaceID, limit+1, offset)
	if err != nil {
		return HistoryListing{}, errcode.Wrap(errcode.Internal, "list apiclient history", err)
	}
	defer s.closeRows(ctx, rows)

	entries, hasMore, err := s.scanHistorySummaries(ctx, rows, limit)
	if err != nil {
		return HistoryListing{}, err
	}
	return HistoryListing{Entries: entries, HasMore: hasMore}, nil
}

func (s *Service) scanHistorySummaries(ctx context.Context, rows *sql.Rows, limit int) ([]HistorySummary, bool, error) {
	entries := make([]HistorySummary, 0)
	hasMore := false
	unlocked := s.vault != nil && s.vault.Snapshot().State == vault.StateUnlocked
	for rows.Next() {
		if len(entries) == limit {
			hasMore = true
			break
		}
		item, err := s.scanOneSummaryRow(ctx, rows, unlocked)
		if err != nil {
			return nil, false, err
		}
		entries = append(entries, item)
	}
	if err := rows.Err(); err != nil {
		return nil, false, errcode.Wrap(errcode.Internal, "iterate apiclient history", err)
	}
	return entries, hasMore, nil
}

func (s *Service) scanOneSummaryRow(ctx context.Context, rows *sql.Rows, unlocked bool) (HistorySummary, error) {
	var (
		item          HistorySummary
		startMS       int64
		sealedSummary []byte
	)
	if err := rows.Scan(
		&item.HistoryID, &item.WorkspaceID, &startMS, &item.Outcome,
		&item.Method, &item.StatusCode, &item.DurationMs,
		&item.BytesSent, &item.BytesReceived, &sealedSummary,
	); err != nil {
		return HistorySummary{}, errcode.Wrap(errcode.Internal, "scan apiclient history", err)
	}
	item.StartedAt = time.UnixMilli(startMS).UTC()
	if !unlocked {
		item.DetailsSealed = true
		return item, nil
	}
	if err := s.applySealedSummary(&item, sealedSummary); err != nil {
		item.DetailsSealed = true
		if !errors.Is(err, vault.ErrLocked) && errcode.CodeOf(err) != errcode.APIClientVaultLocked {
			s.logger.WarnContext(ctx, "unseal apiclient history summary failed", "code", string(errcode.CodeOf(err)))
		}
		return item, nil
	}
	return item, nil
}

func (s *Service) applySealedSummary(item *HistorySummary, sealedSummary []byte) error {
	plain, err := s.vault.OpenRecord(historySummaryBinding(item.WorkspaceID, item.HistoryID), sealedSummary)
	if err != nil {
		if errors.Is(err, vault.ErrLocked) {
			return errcode.New(errcode.APIClientVaultLocked, "vault is locked")
		}
		return errcode.Wrap(errcode.CodeOf(err), "open apiclient history summary", err)
	}
	defer clear(plain)
	var sum historySummaryBody
	if err := json.Unmarshal(plain, &sum); err != nil {
		return errcode.Wrap(errcode.Internal, "decode apiclient history summary", err)
	}
	item.RequestID = sum.RequestID
	item.RequestName = sum.RequestName
	item.RequestPath = sum.RequestPath
	item.Protocol = sum.Protocol
	item.DisplayURL = sum.DisplayURL
	item.EnvName = sum.EnvName
	item.EnvLabel = sum.EnvLabel
	item.ErrorCode = sum.ErrorCode
	return nil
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
	const q = `SELECT started_at, outcome, method, status_code, duration_ms, bytes_sent, bytes_received, sealed_summary, sealed_body
		FROM apiclient_history
		WHERE workspace_id = ? AND history_id = ?`
	var (
		sum           HistorySummary
		startMS       int64
		sealedSummary []byte
		sealedBody    []byte
	)
	sum.HistoryID = historyID
	sum.WorkspaceID = workspaceID
	err := s.db.QueryRowContext(ctx, q, workspaceID, historyID).Scan(
		&startMS, &sum.Outcome, &sum.Method, &sum.StatusCode,
		&sum.DurationMs, &sum.BytesSent, &sum.BytesReceived,
		&sealedSummary, &sealedBody,
	)
	if errors.Is(err, sql.ErrNoRows) {
		return HistoryEntry{}, errcode.New(errcode.APIClientNotFound, "history entry not found")
	}
	if err != nil {
		return HistoryEntry{}, errcode.Wrap(errcode.Internal, "read apiclient history", err)
	}
	sum.StartedAt = time.UnixMilli(startMS).UTC()
	if err := s.applySealedSummary(&sum, sealedSummary); err != nil {
		return HistoryEntry{}, err
	}
	return s.openHistoryEntry(&sum, sealedBody)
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
	if err = json.Unmarshal(jsonBytes, &body); err != nil {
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
	respBytes, err := decodeHistoryResponseBody(&body)
	if err != nil {
		return HistoryEntry{}, err
	}
	return HistoryEntry{
		Summary:               *sum,
		RequestPath:           body.RequestPath,
		Request:               req,
		StatusText:            body.StatusText,
		RequestHeaders:        body.RequestHeaders,
		ResponseHeaders:       body.ResponseHeaders,
		ResponseBody:          respBytes,
		ResponseBodyTruncated: body.ResponseBodyTruncated,
		RequestBodyTruncated:  body.RequestBodyTruncated,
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

func decodeHistoryResponseBody(body *historyBody) ([]byte, error) {
	if body.ResponseBodyBase64 == "" {
		return []byte(body.ResponseBody), nil
	}
	dec, err := base64.StdEncoding.DecodeString(body.ResponseBodyBase64)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "decode apiclient binary response", err)
	}
	return dec, nil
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
	out, err := io.ReadAll(io.LimitReader(zr, MaxHistoryUncompressedBytes+1))
	if closeErr := zr.Close(); closeErr != nil && err == nil {
		err = closeErr
	}
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "read decompressed apiclient history", err)
	}
	if len(out) > MaxHistoryUncompressedBytes {
		clear(out)
		return nil, errcode.New(errcode.APIClientLimitExceeded, "history entry exceeds maximum uncompressed size")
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
