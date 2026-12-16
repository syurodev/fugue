package apiclient

import (
	"context"
	"net/url"
	"path"
	"strings"
	"sync/atomic"

	"github.com/syurodev/fugue/internal/environments"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

// SendInput configures a single Send execution (api-client.mdx §5.1).
type SendInput struct {
	WorkspaceID     string
	RootName        string
	Path            string
	InlineRequest   *Request
	EnvironmentName string
	Caller          CallerKind
	ConfirmWarnings bool
	SaveBodyPath    string
}

type sendPlan struct {
	req      Request
	folders  []Folder
	env      *Environment
	envName  string
	envLabel string
	display  DisplayView
	ht       HTTPTarget
}

// Send executes an HTTP request and emits ordered Exchange events.
// Warnings requiring user confirmation emit EventWarningRequired and return nil
// without opening any secret or making any network connection.
// AC-21 secret binding checks run before SecretPort.OpenSecret is ever called.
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
	plan, err := s.prepareSendPlan(ctx, in)
	if err != nil {
		return err
	}
	prePin, warnings := s.evaluateWarnings(ctx, caller, plan)
	if len(warnings) > 0 && !in.ConfirmWarnings {
		exID, idErr := s.ids.NewID()
		if idErr != nil {
			return errcode.Wrap(errcode.Internal, "generate exchange id", idErr)
		}
		return emit(ExchangeEvent{
			ExchangeID: exID,
			Kind:       EventWarningRequired,
			Timestamp:  s.clk.Now().UTC(),
			WarningRequired: &WarningRequiredEvent{
				Method:     plan.display.Method,
				DisplayURL: plan.display.URL,
				EnvLabel:   plan.envLabel,
				Warnings:   warnings,
			},
		})
	}
	if err := CheckSecretBindings(ctx, in.WorkspaceID, plan.envName, plan.env, &plan.display, s.secretBindings); err != nil {
		return err
	}
	return s.executeExchange(ctx, in, caller, plan, prePin, emit)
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
		ht:       ht,
	}, nil
}

func (s *Service) loadSendRequest(ctx context.Context, in *SendInput) (Request, []Folder, error) {
	if in.InlineRequest != nil {
		req := *in.InlineRequest
		if req.Protocol == "" {
			req.Protocol = ProtocolHTTP
		}
		if err := ValidateRequest(&req); err != nil {
			return Request{}, nil, err
		}
		return req, nil, nil
	}
	rec, err := s.GetRequest(ctx, in.WorkspaceID, in.RootName, in.Path)
	if err != nil {
		return Request{}, nil, err
	}
	folders, err := s.loadFolderChain(ctx, in.WorkspaceID, in.RootName, path.Dir(in.Path))
	if err != nil {
		return Request{}, nil, err
	}
	return rec.Request, folders, nil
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

func (s *Service) evaluateWarnings(ctx context.Context, caller CallerKind, plan *sendPlan) (*PinnedTarget, []WarningItem) {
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
	var prePin *PinnedTarget
	if u, err := url.Parse(plan.display.URL); err == nil && u.Hostname() != "" {
		host, port := hostAndPort(u)
		if pin, perr := s.egress.ResolveAndPin(ctx, caller, host, port); perr == nil {
			prePin = pin
			if caller == CallerUser && pin.MetadataWarning {
				warnings = append(warnings, WarningItem{
					Code:       "metadata_address",
					Message:    "target resolves to a cloud metadata address",
					CanDisable: false,
				})
			}
		}
	}
	return prePin, warnings
}

func writeWarnings(env *Environment, label, method string) []WarningItem {
	if isSafeMethod(method) {
		return nil
	}
	if env != nil && env.WarnBeforeProdWrites != nil && !*env.WarnBeforeProdWrites {
		return nil
	}
	if !isProdOrUnknownLabel(label) {
		return nil
	}
	displayLabel := label
	if displayLabel == "" {
		displayLabel = "unknown"
	}
	return []WarningItem{{
		Code:       "prod_write",
		Message:    "write method " + strings.ToUpper(method) + " targeting " + displayLabel + " environment",
		CanDisable: true,
	}}
}

func isSafeMethod(method string) bool {
	switch strings.ToUpper(strings.TrimSpace(method)) {
	case "GET", "HEAD", "OPTIONS":
		return true
	default:
		return false
	}
}

func isProdOrUnknownLabel(label string) bool {
	switch strings.ToLower(strings.TrimSpace(label)) {
	case environments.TagDev, environments.TagUat, environments.TagStg:
		return false
	default:
		return true
	}
}

func (s *Service) executeExchange(ctx context.Context, in *SendInput, caller CallerKind, plan *sendPlan, prePin *PinnedTarget, emit func(ExchangeEvent) error) error {
	sv, err := s.resolver.ResolveSend(ctx, in.WorkspaceID, &plan.req, plan.folders, plan.env, s.secrets)
	if err != nil {
		return err
	}
	redactor := NewRedactor(sv.UsedSecrets)
	targetURL, err := validateAndBuildURL(&sv)
	if err != nil {
		return err
	}
	headers, err := buildOutboundHeaders(&sv)
	if err != nil {
		return err
	}
	bodyRC, contentType, bodySize, err := buildOutboundBody(ctx, in.WorkspaceID, in.RootName, &sv, s.wsFiles)
	if err != nil {
		return err
	}
	if in.SaveBodyPath != "" {
		tgt, serr := resolveSaveTarget(in.SaveBodyPath)
		if serr != nil {
			closeQuietly(bodyRC)
			return serr
		}
		tgt.close()
	}
	exID, err := s.ids.NewID()
	if err != nil {
		closeQuietly(bodyRC)
		return errcode.Wrap(errcode.Internal, "generate exchange id", err)
	}
	if err := s.acquireSendSlot(in.WorkspaceID, exID, nil); err != nil {
		closeQuietly(bodyRC)
		return err
	}
	exCtx, cancel := context.WithCancel(ctx)
	s.setExchangeCancel(exID, cancel)
	timeout := effectiveTimeout(caller, plan.ht.Settings)
	var timedOut atomic.Bool
	stopTimer := s.startExchangeTimer(exCtx, timeout, &timedOut, cancel)
	defer func() {
		stopTimer()
		cancel()
		s.releaseSendSlot(in.WorkspaceID, exID)
		closeQuietly(bodyRC)
	}()

	return s.runExchangeLifecycle(exCtx, in, exID, caller, plan, prePin, redactor, targetURL, headers, contentType, bodyRC, bodySize, &timedOut, emit)
}

func (s *Service) runExchangeLifecycle(ctx context.Context, in *SendInput, exID string, caller CallerKind, plan *sendPlan, prePin *PinnedTarget, redactor *Redactor, targetURL string, headers []SecretKeyValue, contentType string, bodyRC interface {
	Read([]byte) (int, error)
	Close() error
}, bodySize int64, timedOut *atomic.Bool, emit func(ExchangeEvent) error,
) error {
	emitErr := s.exchangeErrorEmitter(exID, redactor, timedOut, emit)
	if err := s.emitStarted(exID, plan, emit); err != nil {
		return err
	}
	followRedirects, verifyTLS := transportFlags(plan.ht.Settings)
	conn, err := s.transport.Open(ctx, &TransportOpenInput{
		ExchangeID: exID, WorkspaceID: in.WorkspaceID, RootName: in.RootName, EnvironmentName: plan.envName,
		Caller: caller, TargetURL: redact.NewSecret(targetURL), DisplayURL: plan.display.URL,
		FollowRedirects: followRedirects, VerifyTLS: verifyTLS, PreResolved: prePin,
		SaveBodyPath: in.SaveBodyPath, PreviewCapBytes: s.previewCapBytes, MaxResponseBytes: s.maxResponseBytes, Redactor: redactor,
	})
	if err != nil {
		return emitErr("connect", err)
	}
	defer closeQuietly(conn)

	meta, err := conn.Send(ctx, &OutboundMessage{
		Action: plan.display.Method, TargetURL: redact.NewSecret(targetURL),
		Metadata: headers, ContentType: contentType, Body: bodyRC, BodySize: bodySize,
	})
	if err != nil {
		return emitErr("send", err)
	}
	if emitConnErr := s.emitConnectedAndSent(exID, conn, meta, caller == CallerUser && !verifyTLS, emit); emitConnErr != nil {
		return emitConnErr
	}
	return s.receiveAndClose(ctx, exID, conn, emitErr, emit)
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
