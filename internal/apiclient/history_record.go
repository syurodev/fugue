package apiclient

import (
	"bytes"
	"compress/gzip"
	"context"
	"encoding/json"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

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
		displayURL:  redactor.Redact(plan.display.URL),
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
		c.displayURL = c.redactor.Redact(ev.DisplayURL)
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
	c.reqHeaders = c.redactor.RedactHeaders(ev.Headers)
	c.bytesSent = ev.BytesSent
}

func (c *historyCollector) observeReceived(ev *ReceivedEvent) {
	if ev == nil {
		return
	}
	if ev.IsHead {
		c.statusCode = ev.StatusCode
		c.statusText = c.redactor.Redact(ev.StatusText)
		c.respHeaders = c.redactor.RedactHeaders(ev.Headers)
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
			URL:        r.Redact(h.URL),
			Downgraded: h.Downgraded,
		}
	}
	return out
}

func (s *Service) recordExchangeHistory(ctx context.Context, c *historyCollector, runErr error) {
	if s.db == nil || s.vault == nil || c == nil || c.workspaceID == "" {
		return
	}
	rctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), historyBudget)
	defer cancel()

	outcome := resolveHistoryOutcome(ctx, c, runErr)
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
		s.logger.WarnContext(rctx, "record apiclient history failed", "code", string(errcode.CodeOf(err)))
	}
}

func resolveHistoryOutcome(ctx context.Context, c *historyCollector, runErr error) string {
	if c.closedSeen {
		return HistoryOutcomeDone
	}
	if ctx.Err() != nil || errcode.CodeOf(runErr) == errcode.APIClientCanceled {
		return HistoryOutcomeCanceled
	}
	return HistoryOutcomeError
}

const maxSealedHistoryPlaintext = 990_000

func (s *Service) insertHistory(ctx context.Context, c *historyCollector, outcome string, durMs int64) error {
	id, err := s.ids.NewID()
	if err != nil {
		return errcode.Wrap(errcode.Internal, "create history id", err)
	}
	body := c.buildHistoryBody()
	plain, err := encodeHistoryBody(&body)
	if err != nil {
		return err
	}
	defer clear(plain)

	sealed, err := s.vault.SealRecord(historyBinding(c.workspaceID, id), plain)
	if err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "seal apiclient history", err)
	}
	return s.persistHistoryRow(ctx, id, c, outcome, durMs, sealed)
}

func encodeHistoryBody(body *historyBody) ([]byte, error) {
	raw, err := json.Marshal(body)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode apiclient history", err)
	}
	defer clear(raw)
	gz, err := gzipBytes(raw)
	if err != nil {
		return nil, err
	}
	if len(gz) <= maxSealedHistoryPlaintext {
		return gz, nil
	}
	clear(gz)
	// Incompressible bodies near 1 MiB exceed vault.SealRecord's 1,000,000-byte
	// plaintext limit after JSON base64 expansion; trim and mark truncated.
	if len(body.ResponseBody) > 640*1024 {
		body.ResponseBody = body.ResponseBody[:640*1024]
		body.ResponseBodyTruncated = true
	}
	raw2, err := json.Marshal(body)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode trimmed apiclient history", err)
	}
	defer clear(raw2)
	return gzipBytes(raw2)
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

func (s *Service) persistHistoryRow(ctx context.Context, id string, c *historyCollector, outcome string, durMs int64, sealed []byte) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "begin apiclient history", err)
	}
	defer s.rollback(ctx, tx)

	const q = `INSERT INTO apiclient_history (
		history_id, workspace_id, request_id, request_name, protocol, method,
		display_url, env_name, env_label, status_code, outcome, started_at,
		duration_ms, bytes_sent, bytes_received, key_id, sealed_body
	) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`
	if _, err := tx.ExecContext(ctx, q,
		id, c.workspaceID, c.req.ID, c.redactor.Redact(c.req.Name), c.protocol, c.method,
		c.displayURL, c.envName, c.envLabel, c.statusCode, outcome, c.startedAt.UnixMilli(),
		durMs, c.bytesSent, c.bytesReceived, historyKeyID, sealed,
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

func (c *historyCollector) buildHistoryBody() historyBody {
	var redactedBody []byte
	if len(c.respBody) > 0 {
		redactedBody = []byte(c.redactor.Redact(string(c.respBody)))
		if len(redactedBody) > MaxHistoryBodyBytes {
			redactedBody = redactedBody[:MaxHistoryBodyBytes]
			c.bodyTruncated = true
		}
	}
	return historyBody{
		RequestPath:           c.redactor.Redact(c.requestPath),
		Request:               redactHistoryRequest(c.redactor, &c.req),
		StatusText:            c.statusText,
		RequestHeaders:        c.reqHeaders,
		ResponseHeaders:       c.respHeaders,
		ResponseBody:          redactedBody,
		ResponseBodyTruncated: c.bodyTruncated,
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

func redactHistoryRequest(r *Redactor, req *Request) historyRequest {
	out := historyRequest{
		Schema:      req.Schema,
		ID:          req.ID,
		Name:        r.Redact(req.Name),
		Description: r.Redact(req.Description),
		Protocol:    req.Protocol,
		Auth:        redactAuth(r, req.Auth),
		Extract:     append([]ExtractRule(nil), req.Extract...),
		Assert:      append([]AssertRule(nil), req.Assert...),
		Variables:   redactVariables(r, req.Variables),
	}
	if ht, ok := httpTargetOf(req); ok {
		out.HTTP = redactHTTPTarget(r, &ht)
	}
	return out
}

func redactAuth(r *Redactor, a *Auth) *Auth {
	if a == nil {
		return nil
	}
	cp := *a
	cp.Username = r.Redact(cp.Username)
	cp.Password = r.Redact(cp.Password)
	cp.Token = r.Redact(cp.Token)
	cp.APIKeyName = r.Redact(cp.APIKeyName)
	cp.APIKeyValue = r.Redact(cp.APIKeyValue)
	return &cp
}

func redactVariables(r *Redactor, vars []Variable) []Variable {
	if len(vars) == 0 {
		return nil
	}
	out := make([]Variable, len(vars))
	for i, v := range vars {
		out[i] = Variable{Name: v.Name, Value: r.Redact(v.Value)}
	}
	return out
}

func redactHTTPTarget(r *Redactor, ht *HTTPTarget) *HTTPTarget {
	cp := *ht
	cp.URL = r.Redact(cp.URL)
	cp.Query = redactKVs(r, cp.Query)
	cp.Headers = r.RedactHeaders(cp.Headers)
	if cp.Body != nil {
		b := *cp.Body
		b.Text = r.Redact(b.Text)
		b.Form = redactKVs(r, b.Form)
		b.Multipart = redactMultipart(r, b.Multipart)
		cp.Body = &b
	}
	return &cp
}

func redactKVs(r *Redactor, kvs []KeyValue) []KeyValue {
	if len(kvs) == 0 {
		return nil
	}
	out := make([]KeyValue, len(kvs))
	for i, kv := range kvs {
		out[i] = KeyValue{Key: kv.Key, Value: r.Redact(kv.Value), Enabled: kv.Enabled}
	}
	return out
}

func redactMultipart(r *Redactor, parts []MultipartPart) []MultipartPart {
	if len(parts) == 0 {
		return nil
	}
	out := make([]MultipartPart, len(parts))
	for i, p := range parts {
		out[i] = MultipartPart{
			Name: p.Name, Value: r.Redact(p.Value), FilePath: p.FilePath,
			ContentType: p.ContentType, Enabled: p.Enabled,
		}
	}
	return out
}
