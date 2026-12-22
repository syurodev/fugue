package apiclient

import (
	"context"
	"crypto/tls"
	"io"
	"net"
	"net/http"
	"net/http/httptrace"
	"net/url"
	"strings"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// HTTPTransport implements Transport for HTTP/1.1 and HTTP/2 (ALPN).
type HTTPTransport struct {
	egress  *Egress
	cookies *cookieStore
	clk     clock.Clock
	// dialFn overrides the TCP dialer in tests only.
	dialFn func(ctx context.Context, network, addr string) (net.Conn, error)
}

// NewHTTPTransport builds an HTTPTransport.
func NewHTTPTransport(egress *Egress, cookies *cookieStore, clk clock.Clock) *HTTPTransport {
	if clk == nil {
		clk = clock.Real{}
	}
	if egress == nil {
		egress = NewEgress(nil, clk)
	}
	if cookies == nil {
		cookies = newCookieStore()
	}
	return &HTTPTransport{egress: egress, cookies: cookies, clk: clk}
}

// Protocol returns ProtocolHTTP.
func (t *HTTPTransport) Protocol() string { return ProtocolHTTP }

// Open requires a pre-resolved, checked pin matching target host and port (no
// second unwarned resolve). Only CallerUser may disable TLS verification.
func (t *HTTPTransport) Open(_ context.Context, in *TransportOpenInput) (Conn, error) {
	if err := validateOpenPin(in); err != nil {
		return nil, err
	}
	// Explicit caller switch: only CallerUser may disable TLS verification (AC-09).
	var insecureTLS bool
	switch in.Caller {
	case CallerUser:
		insecureTLS = !in.VerifyTLS
	case CallerAgent:
		insecureTLS = false
	default:
		return nil, errcode.New(errcode.APIClientEgressBlocked, "unknown caller kind")
	}
	previewCap := in.PreviewCapBytes
	if previewCap <= 0 {
		previewCap = DefaultPreviewCapBytes
	}
	maxResp := in.MaxResponseBytes
	if maxResp <= 0 {
		maxResp = DefaultMaxResponseBytes
	}
	return &httpConn{
		transport:   t,
		in:          in,
		currentPin:  in.PreResolved,
		insecureTLS: insecureTLS,
		metaTarget:  in.PreResolved.MetadataWarning,
		previewCap:  previewCap,
		maxResp:     maxResp,
		startTime:   t.clk.Now(),
		timings:     PhaseTimings{DNSMs: in.PreResolved.DNSMs},
	}, nil
}

func validateOpenPin(in *TransportOpenInput) error {
	u, err := url.Parse(in.TargetURL.Reveal())
	if err != nil {
		return errcode.New(errcode.APIClientInvalid, "URL is not valid")
	}
	host, port := hostAndPort(u)
	if in.PreResolved == nil || in.PreResolved.Host != host || in.PreResolved.Port != port {
		return errcode.New(errcode.APIClientEgressBlocked, "target address must be pre-resolved and checked before opening")
	}
	if in.PreResolved.MetadataWarning && !in.MetadataConfirmed {
		return errcode.New(errcode.APIClientEgressBlocked, "cloud metadata target requires confirmation")
	}
	return nil
}

func hostAndPort(u *url.URL) (host, port string) {
	host = u.Hostname()
	port = u.Port()
	if port == "" {
		if strings.EqualFold(u.Scheme, schemeHTTPS) {
			port = "443"
		} else {
			port = "80"
		}
	}
	return host, port
}

type httpConn struct {
	transport   *HTTPTransport
	in          *TransportOpenInput
	currentPin  *PinnedTarget
	insecureTLS bool
	metaTarget  bool
	previewCap  int64
	maxResp     int64
	startTime   time.Time

	mu         sync.Mutex
	timings    PhaseTimings
	httpTrs    []*http.Transport
	resp       *http.Response
	bytesSent  int64
	hops       []RedirectHop
	downgraded bool
	protoUsed  string
	lastMethod string
}

func (c *httpConn) Timings() PhaseTimings {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.timings
}

func (c *httpConn) Close() error {
	c.mu.Lock()
	resp := c.resp
	c.resp = nil
	trs := c.httpTrs
	c.httpTrs = nil
	c.mu.Unlock()
	if resp != nil {
		closeQuietly(resp.Body)
	}
	for _, tr := range trs {
		tr.CloseIdleConnections()
	}
	return nil
}

func (c *httpConn) newPinnedTransport(pin *PinnedTarget) *http.Transport {
	dialer := &net.Dialer{Timeout: 30 * time.Second, KeepAlive: 30 * time.Second}
	dialFn := c.transport.dialFn
	if dialFn == nil {
		dialFn = dialer.DialContext
	}
	tr := &http.Transport{
		ForceAttemptHTTP2:  true,
		DisableCompression: true,
		TLSClientConfig: &tls.Config{
			MinVersion:         tls.VersionTLS12,
			InsecureSkipVerify: c.insecureTLS, // #nosec G402 -- user-only per-request setting, flagged in events (AC-09).
			NextProtos:         []string{"h2", "http/1.1"},
		},
		DialContext: func(ctx context.Context, network, _ string) (net.Conn, error) {
			return dialFn(ctx, network, net.JoinHostPort(pin.IP.String(), pin.Port))
		},
	}
	c.mu.Lock()
	c.httpTrs = append(c.httpTrs, tr)
	c.mu.Unlock()
	return tr
}

func (c *httpConn) Send(ctx context.Context, msg *OutboundMessage) (SentMeta, error) {
	reqURL, err := url.Parse(msg.TargetURL.Reveal())
	if err != nil {
		closeQuietly(msg.Body)
		return SentMeta{}, errcode.New(errcode.APIClientInvalid, "URL is not valid")
	}
	headers := make(http.Header)
	for _, h := range msg.Metadata {
		if h.Enabled {
			headers.Add(h.Key, h.Value.Reveal())
		}
	}
	if msg.ContentType != "" && headers.Get("Content-Type") == "" {
		headers.Set("Content-Type", msg.ContentType)
	}
	return c.executeWithRedirects(ctx, msg, reqURL, headers)
}

type hopState struct {
	method  string
	url     *url.URL
	headers http.Header
	// body is nil once a hop has given it to net/http, which closes it when the upload ends.
	body                   io.ReadCloser
	bodySize               int64
	origBodySize           int64
	bodyHasSecretOrUnknown bool
	bodyFactory            func(context.Context) (io.ReadCloser, int64, error)
	authHeaderName         string
	pin                    *PinnedTarget
	jar                    http.CookieJar
	sent                   int64
}

// closeUnsentBody closes a body that no round trip took over.
func (s *hopState) closeUnsentBody() {
	closeQuietly(s.body)
	s.body = nil
}

func (c *httpConn) executeWithRedirects(ctx context.Context, msg *OutboundMessage, curURL *url.URL, headers http.Header) (SentMeta, error) {
	st := &hopState{
		method:                 msg.Action,
		url:                    curURL,
		headers:                headers,
		body:                   msg.Body,
		bodySize:               msg.BodySize,
		origBodySize:           msg.BodySize,
		bodyHasSecretOrUnknown: msg.BodyHasSecretOrUnknown,
		bodyFactory:            msg.BodyFactory,
		authHeaderName:         msg.AuthHeaderName,
		pin:                    c.currentPin,
		jar:                    c.transport.cookies.jar(c.in.WorkspaceID, c.in.EnvironmentName),
	}
	defer st.closeUnsentBody()
	for hop := 0; hop <= MaxRedirects; hop++ {
		meta, done, err := c.runRedirectStep(ctx, st, hop)
		if err != nil || done {
			return meta, err
		}
	}
	return SentMeta{}, errcode.New(errcode.APIClientTooManyRedirects, "exceeded maximum redirect limit of 10")
}

func (c *httpConn) runRedirectStep(ctx context.Context, st *hopState, hop int) (SentMeta, bool, error) {
	if err := c.checkHopURL(st.url); err != nil {
		return SentMeta{}, false, err
	}
	body := st.body
	st.body = nil
	resp, err := c.doOneHop(ctx, st.method, st.url, st.headers, body, st.bodySize, st.pin, st.jar)
	if err != nil {
		return SentMeta{}, false, err
	}
	keepBody := false
	defer func() {
		if !keepBody {
			closeQuietly(resp.Body)
		}
	}()
	st.sent += st.bodySize
	if st.jar != nil {
		st.jar.SetCookies(st.url, resp.Cookies())
	}
	if !c.in.FollowRedirects || !isRedirectStatus(resp.StatusCode) {
		keepBody = true
		return c.finishSend(resp, st.method, st.headers, st.sent), true, nil
	}
	nextURL, nextMethod, hopErr := c.prepareRedirectHop(resp, st)
	if hopErr != nil {
		return SentMeta{}, false, hopErr
	}
	if hop == MaxRedirects {
		return SentMeta{}, false, errcode.New(errcode.APIClientTooManyRedirects, "exceeded maximum redirect limit of 10")
	}
	pin, pinErr := c.pinNextHop(ctx, nextURL)
	if pinErr != nil {
		return SentMeta{}, false, pinErr
	}
	nextBody, nextSize, bodyErr := prepareRedirectBody(ctx, resp.StatusCode, st)
	if bodyErr != nil {
		return SentMeta{}, false, bodyErr
	}
	st.url, st.method, st.pin, st.body, st.bodySize = nextURL, nextMethod, pin, nextBody, nextSize
	return SentMeta{}, false, nil
}

func prepareRedirectBody(ctx context.Context, status int, st *hopState) (io.ReadCloser, int64, error) {
	if status != http.StatusTemporaryRedirect && status != http.StatusPermanentRedirect {
		return nil, 0, nil
	}
	if st.origBodySize == 0 {
		return nil, 0, nil
	}
	if st.bodyFactory == nil {
		return nil, 0, errcode.New(errcode.APIClientInvalid, "redirect 307/308 requires a replayable request body")
	}
	rc, size, err := st.bodyFactory(ctx)
	if err != nil {
		return nil, 0, errcode.Wrap(errcode.CodeOf(err), "reopen body for redirect", err)
	}
	return rc, size, nil
}

func (c *httpConn) checkHopURL(u *url.URL) error {
	if hasCRLFOrNUL(u.String()) {
		return errcode.New(errcode.APIClientInvalid, "URL contains forbidden control characters (CR, LF or NUL)")
	}
	if u.Scheme != ProtocolHTTP && u.Scheme != schemeHTTPS {
		return errcode.New(errcode.APIClientInvalid, "redirect scheme must be http or https")
	}
	return nil
}

// doOneHop owns body: the round tripper closes it, possibly after returning the response,
// because a server may answer while the upload is still being read.
func (c *httpConn) doOneHop(ctx context.Context, method string, u *url.URL, headers http.Header, body io.ReadCloser, bodySize int64, pin *PinnedTarget, jar http.CookieJar) (*http.Response, error) {
	traceCtx := httptrace.WithClientTrace(ctx, c.newTrace())
	var r io.Reader
	if body != nil {
		r = body
	}
	req, err := http.NewRequestWithContext(traceCtx, method, u.String(), r)
	if err != nil {
		closeQuietly(body)
		return nil, errcode.New(errcode.APIClientInvalid, "failed to construct HTTP request")
	}
	for k, vals := range headers {
		for _, v := range vals {
			req.Header.Add(k, v)
		}
	}
	if bodySize > 0 {
		req.ContentLength = bodySize
	}
	if req.Header.Get("Accept-Encoding") == "" {
		req.Header.Set("Accept-Encoding", "gzip, deflate, br, zstd")
	}
	if jar != nil {
		for _, ck := range jar.Cookies(u) {
			req.AddCookie(ck)
		}
	}
	tr := c.newPinnedTransport(pin)
	resp, err := tr.RoundTrip(req)
	if err != nil {
		return nil, c.classifyTransportErr(ctx, err)
	}
	return resp, nil
}

func (c *httpConn) newTrace() *httptrace.ClientTrace {
	var (
		mu                          sync.Mutex
		tcpStart, tlsStart, reqDone time.Time
	)
	return &httptrace.ClientTrace{
		ConnectStart: func(_, _ string) {
			now := c.transport.clk.Now()
			mu.Lock()
			tcpStart = now
			mu.Unlock()
		},
		ConnectDone: func(_, _ string, _ error) {
			now := c.transport.clk.Now()
			mu.Lock()
			start := tcpStart
			mu.Unlock()
			if !start.IsZero() {
				c.mu.Lock()
				c.timings.TCPMs = now.Sub(start).Milliseconds()
				c.mu.Unlock()
			}
		},
		TLSHandshakeStart: func() {
			now := c.transport.clk.Now()
			mu.Lock()
			tlsStart = now
			mu.Unlock()
		},
		TLSHandshakeDone: func(_ tls.ConnectionState, _ error) {
			now := c.transport.clk.Now()
			mu.Lock()
			start := tlsStart
			mu.Unlock()
			if !start.IsZero() {
				c.mu.Lock()
				c.timings.TLSMs = now.Sub(start).Milliseconds()
				c.mu.Unlock()
			}
		},
		WroteRequest: func(_ httptrace.WroteRequestInfo) {
			now := c.transport.clk.Now()
			mu.Lock()
			reqDone = now
			mu.Unlock()
		},
		GotFirstResponseByte: func() {
			now := c.transport.clk.Now()
			mu.Lock()
			start := reqDone
			mu.Unlock()
			if !start.IsZero() {
				c.mu.Lock()
				c.timings.FirstByteMs = now.Sub(start).Milliseconds()
				c.mu.Unlock()
			}
		},
	}
}

func (c *httpConn) prepareRedirectHop(resp *http.Response, st *hopState) (*url.URL, string, error) {
	nextURL, err := parseRedirectLocation(st.url, resp.Header.Get("Location"))
	if err != nil {
		return nil, "", err
	}
	downgraded := strings.EqualFold(st.url.Scheme, schemeHTTPS) && strings.EqualFold(nextURL.Scheme, ProtocolHTTP)
	if downgraded && c.in.Caller == CallerAgent {
		return nil, "", errcode.New(errcode.APIClientEgressBlocked, "HTTPS to HTTP redirect downgrade is blocked for agents")
	}
	if !sameOrigin(st.url, nextURL) {
		if (resp.StatusCode == http.StatusTemporaryRedirect || resp.StatusCode == http.StatusPermanentRedirect) && st.origBodySize > 0 && st.bodyHasSecretOrUnknown {
			return nil, "", errcode.New(errcode.APIClientEgressBlocked, "refusing cross-origin redirect body replay containing secret or file content")
		}
		c.stripSensitiveHeadersForCrossOrigin(st.headers, st.authHeaderName)
	}
	c.recordRedirectHop(resp.StatusCode, nextURL.String(), downgraded)
	nextMethod := st.method
	if isRedirectToGET(resp.StatusCode, st.method) {
		nextMethod = http.MethodGet
		st.headers.Del("Content-Type")
	}
	return nextURL, nextMethod, nil
}

func (c *httpConn) stripSensitiveHeadersForCrossOrigin(headers http.Header, authHeaderName string) {
	headers.Del("Authorization")
	headers.Del("Cookie")
	headers.Del("Proxy-Authorization")
	if authHeaderName != "" {
		headers.Del(authHeaderName)
	}
	if c.in.Redactor == nil {
		return
	}
	for k, vals := range headers {
		for _, v := range vals {
			if c.in.Redactor.ContainsSecret(v) {
				headers.Del(k)
				break
			}
		}
	}
}

func (c *httpConn) recordRedirectHop(status int, rawURL string, downgraded bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if downgraded {
		c.downgraded = true
	}
	c.hops = append(c.hops, RedirectHop{
		StatusCode: status,
		URL:        c.in.Redactor.Redact(rawURL),
		Downgraded: downgraded,
	})
}

func (c *httpConn) isConfirmedMetadataHost(host string) bool {
	return c.in.MetadataConfirmed && c.in.PreResolved != nil && c.in.PreResolved.MetadataWarning && strings.EqualFold(c.in.PreResolved.Host, host)
}

func (c *httpConn) pinNextHop(ctx context.Context, nextURL *url.URL) (*PinnedTarget, error) {
	host, port := hostAndPort(nextURL)
	pin, err := c.transport.egress.ResolveAndPin(ctx, c.in.Caller, host, port)
	if err != nil {
		return nil, err
	}
	if pin.MetadataWarning && !c.isConfirmedMetadataHost(pin.Host) {
		return nil, errcode.New(errcode.APIClientEgressBlocked, "redirect to cloud metadata address is blocked")
	}
	c.mu.Lock()
	c.currentPin = pin
	c.timings.DNSMs += pin.DNSMs
	if pin.MetadataWarning {
		c.metaTarget = true
	}
	c.mu.Unlock()
	return pin, nil
}
