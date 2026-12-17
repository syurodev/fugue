package apiclient

import (
	"bytes"
	"compress/gzip"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"sync/atomic"
	"time"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/vault"
)

const maxSealedHistoryPlaintext = 990_000

type historyCollector struct {
	startedAt   time.Time
	workspaceID string
	requestPath string
	req         Request
	protocol    string
	method      string
	displayURL  string
	envName     string
	envLabel    string
	redactor    *Redactor

	statusCode      int
	statusText      string
	reqHeaders      []KeyValue
	respHeaders     []KeyValue
	respBody        []byte
	bodyTruncated   bool
	timings         PhaseTimings
	bytesSent       int64
	bytesReceived   int64
	redirectChain   []RedirectHop
	errorCode       string
	errorPhase      string
	errorMessage    string
	insecureTLS     bool
	metadataAddress bool
	savedToFile     bool
	savedPath       string
	closedSeen      bool
}

func newHistoryCollector(startedAt time.Time, workspaceID, requestPath string, plan *sendPlan, redactor *Redactor) *historyCollector {
	method := plan.display.Method
	if method == "" {
		method = plan.ht.Method
	}
	return &historyCollector{
		startedAt:   startedAt,
		workspaceID: workspaceID,
		requestPath: requestPath,
		req:         plan.req,
		protocol:    plan.req.Protocol,
		method:      method,
		displayURL:  sanitizeHistoryURL(redactor, plan.display.URL),
		envName:     redactor.Redact(plan.envName),
		envLabel:    redactor.Redact(plan.envLabel),
		redactor:    redactor,
	}
}

func (c *historyCollector) observe(ev *ExchangeEvent) {
	switch ev.Kind {
	case EventStarted:
		c.observeStarted(ev.Started)
	case EventConnected:
		c.observeConnected(ev.Connected)
	case EventSent:
		c.observeSent(ev.Sent)
	case EventReceived:
		c.observeReceived(ev.Received)
	case EventClosed:
		c.observeClosed(ev.Closed)
	case EventError:
		c.observeError(ev.Error)
	case EventWarning, EventWarningRequired:
	}
}

func (c *historyCollector) observeStarted(ev *StartedEvent) {
	if ev == nil {
		return
	}
	if ev.Protocol != "" {
		c.protocol = ev.Protocol
	}
	if ev.Method != "" {
		c.method = ev.Method
	}
	if ev.DisplayURL != "" {
		c.displayURL = sanitizeHistoryURL(c.redactor, ev.DisplayURL)
	}
}

func (c *historyCollector) observeConnected(ev *ConnectedEvent) {
	if ev == nil {
		return
	}
	c.timings = ev.Timings
	c.insecureTLS = ev.InsecureTLS
	c.metadataAddress = ev.MetadataAddress
}

func (c *historyCollector) observeSent(ev *SentEvent) {
	if ev == nil {
		return
	}
	c.reqHeaders = redactHistoryHeaders(c.redactor, ev.Headers)
	c.bytesSent = ev.BytesSent
}

func (c *historyCollector) observeReceived(ev *ReceivedEvent) {
	if ev == nil {
		return
	}
	if ev.IsHead {
		c.statusCode = ev.StatusCode
		c.statusText = c.redactor.Redact(ev.StatusText)
		c.respHeaders = redactHistoryHeaders(c.redactor, ev.Headers)
	}
	if ev.Truncated {
		c.bodyTruncated = true
	}
	if len(ev.Chunk) > 0 && len(c.respBody) < MaxHistoryBodyBytes {
		remain := MaxHistoryBodyBytes - len(c.respBody)
		if len(ev.Chunk) > remain {
			c.respBody = append(c.respBody, ev.Chunk[:remain]...)
			c.bodyTruncated = true
		} else {
			c.respBody = append(c.respBody, ev.Chunk...)
		}
	} else if len(ev.Chunk) > 0 {
		c.bodyTruncated = true
	}
}

func (c *historyCollector) observeClosed(ev *ClosedEvent) {
	if ev == nil {
		return
	}
	c.closedSeen = true
	c.statusCode = ev.StatusCode
	c.timings = ev.Timings
	c.bytesSent = ev.BytesSent
	c.bytesReceived = ev.BytesReceived
	if ev.BodyTruncated {
		c.bodyTruncated = true
	}
	c.savedToFile = ev.SavedToFile
	c.savedPath = c.redactor.Redact(ev.SavedPath)
	c.insecureTLS = ev.InsecureTLS
	c.metadataAddress = ev.MetadataAddress
	c.redirectChain = redactRedirectChain(c.redactor, ev.RedirectChain)
}

func (c *historyCollector) observeError(ev *ErrorEvent) {
	if ev == nil {
		return
	}
	c.errorCode = string(ev.Code)
	c.errorPhase = ev.Phase
	c.errorMessage = c.redactor.Redact(ev.Message)
}

func redactRedirectChain(r *Redactor, hops []RedirectHop) []RedirectHop {
	if len(hops) == 0 {
		return nil
	}
	out := make([]RedirectHop, len(hops))
	for i, h := range hops {
		out[i] = RedirectHop{
			StatusCode: h.StatusCode,
			URL:        sanitizeHistoryURL(r, h.URL),
			Downgraded: h.Downgraded,
		}
	}
	return out
}

// recordPreExchangeError records a failed send that had a resolved plan but
// failed before runExchangeLifecycle (e.g. egress block, missing secret, slot limit).
func (s *Service) recordPreExchangeError(ctx context.Context, in *SendInput, plan *sendPlan, runErr error) {
	if plan == nil || runErr == nil {
		return
	}
	var extra []redact.Secret
	for _, rawURL := range []string{plan.ht.URL, plan.display.URL} {
		if _, _, pass, hasUser := extractURLUserinfo(rawURL); hasUser && pass != "" {
			extra = append(extra, redact.NewSecret(pass))
		}
	}
	col := newHistoryCollector(s.clk.Now().UTC(), in.WorkspaceID, in.Path, plan, NewRedactor(extra))
	s.recordExchangeHistory(ctx, col, nil, runErr)
}

// recordExchangeHistory seals and persists the exchange summary and body.
// It runs synchronously with historyBudget (10s) after EventClosed has already
// been emitted to the stream, so the final event is never delayed by storage
// beyond historyBudget. When the vault is locked, nothing is recorded and an
// Info log is emitted with only the stable code (no content).
func (s *Service) recordExchangeHistory(ctx context.Context, c *historyCollector, timedOut *atomic.Bool, runErr error) {
	if s.db == nil || s.vault == nil || c == nil || c.workspaceID == "" {
		return
	}
	rctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), historyBudget)
	defer cancel()

	if s.vault.Snapshot().State != vault.StateUnlocked {
		s.logger.InfoContext(rctx, "skip apiclient history while vault locked", "code", string(errcode.APIClientVaultLocked))
		return
	}
	outcome := resolveHistoryOutcome(ctx, c, timedOut, runErr)
	if outcome != HistoryOutcomeDone && c.errorCode == "" && runErr != nil {
		c.errorCode = string(errcode.CodeOf(runErr))
		_, msg := errcode.Expose(runErr)
		c.errorMessage = c.redactor.Redact(msg)
	}
	durMs := c.timings.TotalMs
	if durMs <= 0 {
		durMs = max(s.clk.Now().Sub(c.startedAt).Milliseconds(), 0)
	}
	if err := s.insertHistory(rctx, c, outcome, durMs); err != nil {
		s.logInsertHistoryErr(rctx, err)
	}
}

func (s *Service) logInsertHistoryErr(ctx context.Context, err error) {
	if errors.Is(err, vault.ErrLocked) || errcode.CodeOf(err) == errcode.APIClientVaultLocked {
		s.logger.InfoContext(ctx, "skip apiclient history while vault locked", "code", string(errcode.APIClientVaultLocked))
		return
	}
	s.logger.WarnContext(ctx, "record apiclient history failed", "code", string(errcode.CodeOf(err)))
}

func resolveHistoryOutcome(ctx context.Context, c *historyCollector, timedOut *atomic.Bool, runErr error) string {
	if c.closedSeen {
		return HistoryOutcomeDone
	}
	if (timedOut != nil && timedOut.Load()) ||
		errcode.CodeOf(runErr) == errcode.APIClientTimeout ||
		c.errorCode == string(errcode.APIClientTimeout) {
		return HistoryOutcomeError
	}
	if ctx.Err() != nil || errcode.CodeOf(runErr) == errcode.APIClientCanceled {
		return HistoryOutcomeCanceled
	}
	return HistoryOutcomeError
}

func (s *Service) insertHistory(ctx context.Context, c *historyCollector, outcome string, durMs int64) error {
	id, err := s.ids.NewID()
	if err != nil {
		return errcode.Wrap(errcode.Internal, "create history id", err)
	}
	sumPlain, err := marshalNoEscapeHTML(&historySummaryBody{
		RequestID:   c.req.ID,
		RequestName: capSummaryString(c.redactor.Redact(c.req.Name), MaxHistoryRequestNameBytes),
		RequestPath: c.redactor.Redact(c.requestPath),
		Protocol:    c.protocol,
		DisplayURL:  capSummaryString(c.displayURL, MaxHistoryDisplayURLBytes),
		EnvName:     c.envName,
		EnvLabel:    c.envLabel,
		ErrorCode:   c.errorCode,
	})
	if err != nil {
		return errcode.Wrap(errcode.Internal, "encode apiclient history summary", err)
	}
	defer clear(sumPlain)

	sealedSummary, err := s.vault.SealRecord(historySummaryBinding(c.workspaceID, id), sumPlain)
	if err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "seal apiclient history summary", err)
	}

	body := c.buildHistoryBody()
	plain, err := encodeHistoryBody(&body)
	if err != nil {
		return err
	}
	defer clear(plain)

	sealedBody, err := s.vault.SealRecord(historyBinding(c.workspaceID, id), plain)
	if err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "seal apiclient history", err)
	}
	return s.persistHistoryRow(ctx, id, c, outcome, durMs, sealedSummary, sealedBody)
}

func marshalNoEscapeHTML(v any) ([]byte, error) {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(v); err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode apiclient history json", err)
	}
	return bytes.TrimSuffix(buf.Bytes(), []byte("\n")), nil
}

func encodeHistoryBody(body *historyBody) ([]byte, error) {
	for {
		raw, err := marshalNoEscapeHTML(body)
		if err != nil {
			return nil, err
		}
		gz, gzErr := gzipBytes(raw)
		rawLen := len(raw)
		clear(raw)
		if gzErr != nil {
			return nil, gzErr
		}
		if rawLen <= MaxHistoryUncompressedBytes && len(gz) <= maxSealedHistoryPlaintext {
			return gz, nil
		}
		clear(gz)
		if !shrinkHistoryBody(body) {
			return nil, errcode.New(errcode.APIClientLimitExceeded, "history entry exceeds sealed record limit")
		}
	}
}

func shrinkHistoryBody(body *historyBody) bool {
	if body.Request.HTTP != nil && body.Request.HTTP.Body != nil && len(body.Request.HTTP.Body.Text) > 0 {
		next := len(body.Request.HTTP.Body.Text) / 2
		if next < 1024 {
			next = 0
		}
		body.Request.HTTP.Body.Text = trimUTF8(body.Request.HTTP.Body.Text, next)
		body.RequestBodyTruncated = true
		return true
	}
	if len(body.ResponseBody) > 0 {
		next := len(body.ResponseBody) / 2
		if next < 1024 {
			next = 0
		}
		body.ResponseBody = trimUTF8(body.ResponseBody, next)
		body.ResponseBodyTruncated = true
		return true
	}
	if len(body.ResponseBodyBase64) > 0 {
		if shrinkBinaryResponse(body) {
			return true
		}
	}
	if len(body.ResponseHeaders) > 0 || len(body.RequestHeaders) > 0 {
		body.ResponseHeaders = nil
		body.RequestHeaders = nil
		return true
	}
	return false
}

func shrinkBinaryResponse(body *historyBody) bool {
	if body.ResponseBodyBase64 == "" {
		return false
	}
	raw, err := base64.StdEncoding.DecodeString(body.ResponseBodyBase64)
	if err != nil {
		body.ResponseBodyBase64 = ""
		body.ResponseBodyTruncated = true
		return true
	}
	// Shrink by 3/4 per step; incompressible 1 MiB binary payloads expand by
	// ~4/3 under base64 + gzip framing and may be trimmed slightly below 1 MiB
	// to fit maxSealedHistoryPlaintext.
	next := (len(raw) * 3) / 4
	if next < 1024 {
		body.ResponseBodyBase64 = ""
	} else {
		body.ResponseBodyBase64 = base64.StdEncoding.EncodeToString(raw[:next])
	}
	body.ResponseBodyTruncated = true
	return true
}

func gzipBytes(src []byte) ([]byte, error) {
	var buf bytes.Buffer
	zw := gzip.NewWriter(&buf)
	if _, err := zw.Write(src); err != nil {
		return nil, errcode.Wrap(errcode.Internal, "compress apiclient history", err)
	}
	if err := zw.Close(); err != nil {
		return nil, errcode.Wrap(errcode.Internal, "finish compressing apiclient history", err)
	}
	return buf.Bytes(), nil
}

func (s *Service) persistHistoryRow(ctx context.Context, id string, c *historyCollector, outcome string, durMs int64, sealedSummary, sealedBody []byte) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "begin apiclient history", err)
	}
	defer s.rollback(ctx, tx)

	const q = `INSERT INTO apiclient_history (
		history_id, workspace_id, started_at, outcome, method, status_code,
		duration_ms, bytes_sent, bytes_received, key_id, sealed_summary, sealed_body
	) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`
	if _, err := tx.ExecContext(ctx, q,
		id, c.workspaceID, c.startedAt.UnixMilli(), outcome, c.method, c.statusCode,
		durMs, c.bytesSent, c.bytesReceived, historyKeyID, sealedSummary, sealedBody,
	); err != nil {
		return errcode.Wrap(errcode.Internal, "insert apiclient history", err)
	}
	if err := pruneHistory(ctx, tx, c.workspaceID, s.clk.Now()); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return errcode.Wrap(errcode.Internal, "commit apiclient history", err)
	}
	return nil
}

func trimIncompleteTrailingUTF8(b []byte) []byte {
	for trim := 1; trim <= 3 && trim <= len(b); trim++ {
		if utf8.Valid(b[:len(b)-trim]) {
			return b[:len(b)-trim]
		}
	}
	return b
}

func (c *historyCollector) redactResponseBody() (redactedText, redactedB64 string) {
	if len(c.respBody) == 0 {
		return "", ""
	}
	bodyBytes := c.respBody
	if c.bodyTruncated && !utf8.Valid(bodyBytes) {
		bodyBytes = trimIncompleteTrailingUTF8(bodyBytes)
	}
	if utf8.Valid(bodyBytes) {
		redactedText = c.redactor.Redact(string(bodyBytes))
		if len(redactedText) > MaxHistoryBodyBytes {
			redactedText = trimUTF8(redactedText, MaxHistoryBodyBytes)
			c.bodyTruncated = true
		}
		return redactedText, ""
	}
	// Non-UTF-8 binary responses are stored losslessly as base64 after
	// redaction so invalid UTF-8 bytes are preserved without corruption.
	raw := []byte(c.redactor.Redact(string(bodyBytes)))
	if len(raw) > MaxHistoryBodyBytes {
		raw = raw[:MaxHistoryBodyBytes]
		c.bodyTruncated = true
	}
	return "", base64.StdEncoding.EncodeToString(raw)
}

func (c *historyCollector) buildHistoryBody() historyBody {
	redactedText, redactedB64 := c.redactResponseBody()
	req, reqBodyTruncated := redactHistoryRequest(c.redactor, &c.req)
	return historyBody{
		RequestPath:           c.redactor.Redact(c.requestPath),
		Request:               req,
		StatusText:            c.statusText,
		RequestHeaders:        c.reqHeaders,
		ResponseHeaders:       c.respHeaders,
		ResponseBody:          redactedText,
		ResponseBodyBase64:    redactedB64,
		ResponseBodyTruncated: c.bodyTruncated,
		RequestBodyTruncated:  reqBodyTruncated,
		Timings:               c.timings,
		RedirectChain:         c.redirectChain,
		ErrorCode:             c.errorCode,
		ErrorPhase:            c.errorPhase,
		ErrorMessage:          c.errorMessage,
		InsecureTLS:           c.insecureTLS,
		MetadataAddress:       c.metadataAddress,
		SavedToFile:           c.savedToFile,
		SavedPath:             c.savedPath,
	}
}
