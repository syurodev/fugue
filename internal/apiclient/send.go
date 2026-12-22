package apiclient

import (
	"context"
	"encoding/base64"
	"io"
	"net/url"
	"path"
	"strings"
	"sync/atomic"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// SendInput configures a single Send execution (api-client.mdx §5.1).
type SendInput struct {
	WorkspaceID              string
	RootName                 string
	Path                     string
	InlineRequest            *Request
	EnvironmentName          string
	Owner                    string
	Caller                   CallerKind
	WarningConfirmationToken string
	SaveGrantToken           string
}

type sendPlan struct {
	req      Request
	folders  []Folder
	env      *Environment
	envName  string
	envLabel string
	display  DisplayView
	warnURL  string
	ht       HTTPTarget
}

// Send executes an HTTP request and emits ordered Exchange events.
// Warnings requiring user confirmation emit EventWarningRequired with a
// one-shot, connection-bound token and return nil without opening any secret or
// making any network connection. AC-21 secret binding checks run before
// SecretPort.OpenSecret is ever called.
func (s *Service) Send(ctx context.Context, in *SendInput, emit func(ExchangeEvent) error) error {
	if in == nil {
		return errcode.New(errcode.APIClientInvalid, "send input is required")
	}
	if emit == nil {
		return errcode.New(errcode.APIClientInvalid, "event emitter is required")
	}
	caller := in.Caller
	if caller == "" {
		caller = CallerUser
	}
	if caller != CallerUser && caller != CallerAgent {
		return errcode.New(errcode.APIClientEgressBlocked, "unknown caller kind")
	}
	plan, err := s.prepareSendPlan(ctx, in)
	if err != nil {
		return err
	}
	return s.finishPlannedSend(ctx, in, caller, plan, emit)
}

func (s *Service) emitWarningRequired(in *SendInput, plan *sendPlan, digest [32]byte, warnings []WarningItem, emit func(ExchangeEvent) error) error {
	exID, idErr := s.ids.NewID()
	if idErr != nil {
		return errcode.Wrap(errcode.Internal, "generate exchange id", idErr)
	}
	raw := make([]byte, warningTokenBytes)
	if rngErr := s.rng.Read(raw); rngErr != nil {
		return errcode.Wrap(errcode.Internal, "generate warning confirmation token", rngErr)
	}
	tok := s.warnTokens.issue(in.Owner, in.WorkspaceID, digest, raw, s.clk.Now())
	return emit(ExchangeEvent{
		ExchangeID: exID,
		Kind:       EventWarningRequired,
		Timestamp:  s.clk.Now().UTC(),
		WarningRequired: &WarningRequiredEvent{
			Method:            plan.display.Method,
			DisplayURL:        plan.warnURL,
			EnvName:           plan.envName,
			EnvLabel:          plan.envLabel,
			ConfirmationToken: tok,
			Warnings:          warnings,
		},
	})
}

func (s *Service) prepareSendPlan(ctx context.Context, in *SendInput) (*sendPlan, error) {
	req, folders, err := s.loadSendRequest(ctx, in)
	if err != nil {
		return nil, err
	}
	env, envName, err := s.loadSendEnvironment(ctx, in)
	if err != nil {
		return nil, err
	}
	display, err := s.resolver.ResolveDisplay(&req, folders, env)
	if err != nil {
		return nil, err
	}
	ht, ok := httpTargetOf(&req)
	if !ok {
		return nil, errcode.New(errcode.APIClientUnsupportedProtocol, "protocol "+req.Protocol+" is not supported yet")
	}
	label := ""
	if env != nil {
		label = env.EnvLabel
	}
	return &sendPlan{
		req:      req,
		folders:  folders,
		env:      env,
		envName:  envName,
		envLabel: label,
		display:  display,
		warnURL:  buildDisplayWarnURL(&display),
		ht:       ht,
	}, nil
}

func buildDisplayWarnURL(display *DisplayView) string {
	u, err := url.Parse(display.URL)
	if err != nil {
		return display.URL
	}
	q := u.Query()
	for _, kv := range display.Query {
		if kv.IsEnabled() {
			q.Add(kv.Key, kv.Value)
		}
	}
	if display.Auth != nil && display.Auth.Type == AuthAPIKey && strings.EqualFold(display.Auth.APIKeyIn, "query") {
		q.Add(display.Auth.APIKeyName, display.Auth.APIKeyValue)
	}
	u.RawQuery = q.Encode()
	return u.String()
}

func inlineSendRequest(in *SendInput) (Request, error) {
	req := *in.InlineRequest
	if req.Protocol == "" {
		req.Protocol = ProtocolHTTP
	}
	return req, ValidateRequest(&req)
}

func (s *Service) loadSendRequest(ctx context.Context, in *SendInput) (Request, []Folder, error) {
	var req Request
	if in.InlineRequest != nil {
		inline, err := inlineSendRequest(in)
		if err != nil {
			return Request{}, nil, err
		}
		req = inline
	} else {
		rec, err := s.GetRequest(ctx, in.WorkspaceID, in.RootName, in.Path)
		if err != nil {
			return Request{}, nil, err
		}
		req = rec.Request
	}
	// An editor sends its unsaved draft together with the file's path so the folders above it still apply.
	if in.Path == "" {
		return req, nil, nil
	}
	folders, err := s.loadFolderChain(ctx, in.WorkspaceID, in.RootName, path.Dir(in.Path))
	if err != nil {
		return Request{}, nil, err
	}
	return req, folders, nil
}

func (s *Service) loadSendEnvironment(ctx context.Context, in *SendInput) (*Environment, string, error) {
	envName := in.EnvironmentName
	fromActive := false
	if envName == "" && s.activeEnv != nil {
		active, err := s.activeEnv.GetActiveEnvironment(ctx, in.WorkspaceID)
		if err != nil {
			return nil, "", errcode.Wrap(errcode.CodeOf(err), "get active environment", err)
		}
		envName = active
		fromActive = active != ""
	}
	if envName == "" {
		return nil, "", nil
	}
	parsed, found, err := s.loadPreviewEnvironment(ctx, in.WorkspaceID, in.RootName, envName, fromActive)
	if err != nil {
		return nil, "", err
	}
	if !found {
		return nil, "", nil
	}
	return &parsed, envName, nil
}

func (s *Service) evaluateWarnings(ctx context.Context, caller CallerKind, plan *sendPlan) (*PinnedTarget, []WarningItem, error) {
	var warnings []WarningItem
	if caller == CallerUser {
		warnings = append(warnings, writeWarnings(plan.env, plan.envLabel, plan.display.Method)...)
		if plan.ht.Settings != nil && plan.ht.Settings.VerifyTLS != nil && !*plan.ht.Settings.VerifyTLS {
			warnings = append(warnings, WarningItem{
				Code:       "insecure_tls",
				Message:    "TLS certificate verification is disabled for this request",
				CanDisable: false,
			})
		}
	}
	u, err := url.Parse(plan.display.URL)
	if err != nil || u.Hostname() == "" {
		return nil, nil, errcode.New(errcode.APIClientInvalid, "URL host is invalid or missing")
	}
	if strings.Contains(u.Hostname(), "{{") || strings.Contains(u.Hostname(), "}}") {
		return nil, nil, errcode.New(errcode.APIClientInvalid, "secret variable is not allowed in URL host")
	}
	host, port := hostAndPort(u)
	pin, perr := s.egress.ResolveAndPin(ctx, caller, host, port)
	if perr != nil {
		return nil, nil, perr
	}
	if caller == CallerUser && pin.MetadataWarning {
		warnings = append(warnings, WarningItem{
			Code:       "metadata_address",
			Message:    "target resolves to a cloud metadata address",
			CanDisable: false,
		})
	}
	return pin, warnings, nil
}

func (s *Service) validateSaveGrant(in *SendInput) error {
	if in.SaveGrantToken == "" {
		return nil
	}
	_, err := s.grants.peek(in.SaveGrantToken, in.Owner, in.WorkspaceID, s.clk.Now())
	return err
}

func (s *Service) makeSpendSaveGrant(in *SendInput) func() (string, bool, error) {
	if in.SaveGrantToken == "" {
		return nil
	}
	tok, owner, wsID := in.SaveGrantToken, in.Owner, in.WorkspaceID
	return func() (string, bool, error) {
		grant, err := s.grants.spend(tok, owner, wsID, s.clk.Now())
		if err != nil {
			return "", false, err
		}
		return grant.path, grant.overwriteAllowed, nil
	}
}

type preparedSend struct {
	exID                   string
	redactor               *Redactor
	targetURL              string
	headers                []SecretKeyValue
	authHeaderName         string
	contentType            string
	bodyRC                 io.ReadCloser
	bodySize               int64
	bodyFactory            func(context.Context) (io.ReadCloser, int64, error)
	bodyHasSecretOrUnknown bool
	spendSaveGrant         func() (string, bool, error)
	metaConfirmed          bool
}

func (s *Service) executeExchange(ctx context.Context, in *SendInput, caller CallerKind, plan *sendPlan, prePin *PinnedTarget, metaConfirmed bool, emit func(ExchangeEvent) error) error {
	sv, err := s.resolver.ResolveSend(ctx, in.WorkspaceID, &plan.req, plan.folders, plan.env, s.secrets)
	if err != nil {
		s.recordPreExchangeError(ctx, in, plan, err)
		return err
	}
	if _, _, _, hasUser := extractURLUserinfo(plan.display.URL); hasUser {
		return errcode.New(errcode.APIClientContainsSecret, "request URL must not contain userinfo credentials; use Basic auth with a secret variable instead")
	}
	if _, _, _, hasUser := extractURLUserinfo(sv.URL.Reveal()); hasUser {
		return errcode.New(errcode.APIClientContainsSecret, "request URL must not contain userinfo credentials; use Basic auth with a secret variable instead")
	}
	prep, err := s.buildPreparedSend(ctx, in, &sv, metaConfirmed)
	if err != nil {
		s.recordPreExchangeError(ctx, in, plan, err)
		return err
	}
	exCtx, cancel := context.WithCancel(ctx)
	if slotErr := s.acquireSendSlot(in.WorkspaceID, prep.exID, cancel); slotErr != nil {
		cancel()
		closeQuietly(prep.bodyRC)
		s.recordPreExchangeError(ctx, in, plan, slotErr)
		return slotErr
	}
	var timedOut atomic.Bool
	stopTimer := s.startExchangeTimer(exCtx, effectiveTimeout(caller, plan.ht.Settings), &timedOut, cancel)
	defer func() {
		stopTimer()
		cancel()
		s.releaseSendSlot(in.WorkspaceID, prep.exID)
		closeQuietly(prep.bodyRC)
	}()
	return s.runExchangeLifecycle(exCtx, in, caller, plan, prePin, prep, &timedOut, emit)
}

func collectSendSecrets(sv *SendView) []redact.Secret {
	out := append([]redact.Secret(nil), sv.UsedSecrets...)
	if sv.Auth != nil && sv.Auth.Type == AuthBasic {
		creds := sv.Auth.Username + ":" + sv.Auth.Password.Reveal()
		for _, enc := range []*base64.Encoding{
			base64.StdEncoding,
			base64.RawStdEncoding,
			base64.URLEncoding,
			base64.RawURLEncoding,
		} {
			b64 := enc.EncodeToString([]byte(creds))
			out = append(out, redact.NewSecret(b64), redact.NewSecret("Basic "+b64))
		}
	}
	return out
}

func (s *Service) buildPreparedSend(ctx context.Context, in *SendInput, sv *SendView, metaConfirmed bool) (*preparedSend, error) {
	if gerr := s.validateSaveGrant(in); gerr != nil {
		return nil, gerr
	}
	targetURL, err := validateAndBuildURL(sv)
	if err != nil {
		return nil, err
	}
	headers, err := buildOutboundHeaders(sv)
	if err != nil {
		return nil, err
	}
	redactor := NewRedactor(collectSendSecrets(sv))
	body, err := buildOutboundBody(ctx, in.WorkspaceID, in.RootName, sv, s.wsFiles, redactor)
	if err != nil {
		return nil, err
	}
	exID, idErr := s.ids.NewID()
	if idErr != nil {
		closeQuietly(body.rc)
		return nil, errcode.Wrap(errcode.Internal, "generate exchange id", idErr)
	}
	authHdr := ""
	if sv.Auth != nil && sv.Auth.Type == AuthAPIKey && !strings.EqualFold(sv.Auth.APIKeyIn, "query") {
		authHdr = sv.Auth.APIKeyName
	}
	return &preparedSend{
		exID:                   exID,
		redactor:               redactor,
		targetURL:              targetURL,
		headers:                headers,
		authHeaderName:         authHdr,
		contentType:            body.contentType,
		bodyRC:                 body.rc,
		bodySize:               body.size,
		bodyFactory:            body.factory,
		bodyHasSecretOrUnknown: body.hasSecretOrUnknown,
		spendSaveGrant:         s.makeSpendSaveGrant(in),
		metaConfirmed:          metaConfirmed,
	}, nil
}

func (s *Service) runExchangeLifecycle(ctx context.Context, in *SendInput, caller CallerKind, plan *sendPlan, prePin *PinnedTarget, prep *preparedSend, timedOut *atomic.Bool, emit func(ExchangeEvent) error) (retErr error) {
	wrappedEmit, finishHistory := s.wrapHistoryEmit(in, plan, prep, emit)
	defer func() { finishHistory(ctx, timedOut, retErr) }()
	emitErr := s.exchangeErrorEmitter(prep.exID, prep.redactor, timedOut, wrappedEmit)
	if err := s.emitStarted(prep.exID, plan, wrappedEmit); err != nil {
		return err
	}
	followRedirects, verifyTLS := transportFlags(plan.ht.Settings)
	conn, err := s.transport.Open(ctx, &TransportOpenInput{
		ExchangeID: prep.exID, WorkspaceID: in.WorkspaceID, RootName: in.RootName, EnvironmentName: plan.envName,
		Caller: caller, TargetURL: redact.NewSecret(prep.targetURL), DisplayURL: plan.display.URL,
		FollowRedirects: followRedirects, VerifyTLS: verifyTLS, MetadataConfirmed: prep.metaConfirmed,
		PreResolved: prePin, SpendSaveGrant: prep.spendSaveGrant,
		PreviewCapBytes: s.previewCapBytes, MaxResponseBytes: s.maxResponseBytes, Redactor: prep.redactor,
	})
	if err != nil {
		return emitErr("connect", err)
	}
	defer closeQuietly(conn)

	body := prep.bodyRC
	prep.bodyRC = nil // Send owns it from here; the upload may outlive this exchange's headers.
	meta, err := conn.Send(ctx, &OutboundMessage{
		Action: plan.display.Method, TargetURL: redact.NewSecret(prep.targetURL),
		Metadata: prep.headers, AuthHeaderName: prep.authHeaderName,
		ContentType: prep.contentType, Body: body, BodySize: prep.bodySize, BodyFactory: prep.bodyFactory,
		BodyHasSecretOrUnknown: prep.bodyHasSecretOrUnknown,
	})
	if err != nil {
		return emitErr("send", err)
	}
	if emitConnErr := s.emitConnectedAndSent(prep.exID, conn, meta, caller == CallerUser && !verifyTLS, wrappedEmit); emitConnErr != nil {
		return emitConnErr
	}
	return s.receiveAndClose(ctx, prep.exID, conn, emitErr, wrappedEmit)
}

func transportFlags(settings *HTTPSettings) (followRedirects, verifyTLS bool) {
	followRedirects, verifyTLS = true, true
	if settings == nil {
		return followRedirects, verifyTLS
	}
	if settings.FollowRedirects != nil {
		followRedirects = *settings.FollowRedirects
	}
	if settings.VerifyTLS != nil {
		verifyTLS = *settings.VerifyTLS
	}
	return followRedirects, verifyTLS
}

func (s *Service) exchangeErrorEmitter(exID string, redactor *Redactor, timedOut *atomic.Bool, emit func(ExchangeEvent) error) func(string, error) error {
	return func(phase string, err error) error {
		if timedOut.Load() {
			err = errcode.New(errcode.APIClientTimeout, "request timed out")
		}
		code := errcode.CodeOf(err)
		if code == "" {
			code = errcode.Internal
		}
		_, msg := errcode.Expose(err)
		if e := emit(ExchangeEvent{
			ExchangeID: exID,
			Kind:       EventError,
			Timestamp:  s.clk.Now().UTC(),
			Error:      &ErrorEvent{Code: code, Phase: phase, Message: redactor.Redact(msg)},
		}); e != nil {
			return e
		}
		return err
	}
}

func (s *Service) emitStarted(exID string, plan *sendPlan, emit func(ExchangeEvent) error) error {
	return emit(ExchangeEvent{
		ExchangeID: exID,
		Kind:       EventStarted,
		Timestamp:  s.clk.Now().UTC(),
		Started: &StartedEvent{
			Protocol: plan.req.Protocol, Method: plan.display.Method,
			DisplayURL: plan.display.URL, EnvName: plan.envName, EnvLabel: plan.envLabel,
		},
	})
}

func (s *Service) emitConnectedAndSent(exID string, conn Conn, meta SentMeta, insecureTLS bool, emit func(ExchangeEvent) error) error {
	metaAddr := false
	if hc, ok := conn.(*httpConn); ok {
		hc.mu.Lock()
		metaAddr = hc.metaTarget
		hc.mu.Unlock()
	}
	if err := emit(ExchangeEvent{
		ExchangeID: exID, Kind: EventConnected, Timestamp: s.clk.Now().UTC(),
		Connected: &ConnectedEvent{ProtocolUsed: meta.ProtocolUsed, Timings: conn.Timings(), InsecureTLS: insecureTLS, MetadataAddress: metaAddr},
	}); err != nil {
		return err
	}
	return emit(ExchangeEvent{
		ExchangeID: exID, Kind: EventSent, Timestamp: s.clk.Now().UTC(),
		Sent: &SentEvent{Method: meta.Action, Headers: meta.Metadata, BytesSent: meta.BytesSent, ProtocolUsed: meta.ProtocolUsed},
	})
}

func (s *Service) receiveAndClose(ctx context.Context, exID string, conn Conn, emitErr func(string, error) error, emit func(ExchangeEvent) error) error {
	statusCode := 0
	summary, err := conn.Receive(ctx, func(ev ExchangeEvent) error {
		if ev.Received != nil && ev.Received.IsHead {
			statusCode = ev.Received.StatusCode
		}
		return emit(ev)
	})
	if err != nil {
		return emitErr("receive", err)
	}
	if closeErr := emit(ExchangeEvent{
		ExchangeID: exID, Kind: EventClosed, Timestamp: s.clk.Now().UTC(),
		Closed: &ClosedEvent{
			StatusCode: statusCode, Timings: summary.Timings, BytesSent: summary.BytesSent,
			BytesReceived: summary.BytesReceived, BodyTruncated: summary.BodyTruncated,
			SavedToFile: summary.SavedToFile, SavedPath: summary.SavedPath,
			RedirectChain: summary.RedirectChain, InsecureTLS: summary.InsecureTLS, MetadataAddress: summary.MetadataTarget,
		},
	}); closeErr != nil {
		return closeErr
	}
	s.logger.InfoContext(ctx, "apiclient exchange completed",
		"exchange_id", exID, "duration_ms", summary.Timings.TotalMs,
		"status_code", statusCode, "bytes_sent", summary.BytesSent, "bytes_received", summary.BytesReceived,
	)
	return nil
}
