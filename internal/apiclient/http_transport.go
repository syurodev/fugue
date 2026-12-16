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
}

// NewHTTPTransport builds an HTTPTransport.
func NewHTTPTransport(egress *Egress, cookies *cookieStore, clk clock.Clock) *HTTPTransport {
	if egress == nil {
		egress = NewEgress(nil)
	}
	if cookies == nil {
		cookies = newCookieStore()
	}
	if clk == nil {
		clk = clock.Real{}
	}
	return &HTTPTransport{egress: egress, cookies: cookies, clk: clk}
}

// Protocol returns ProtocolHTTP.
func (t *HTTPTransport) Protocol() string { return ProtocolHTTP }

// Open validates and pins the first hop target, then returns an httpConn.
func (t *HTTPTransport) Open(ctx context.Context, in *TransportOpenInput) (Conn, error) {
	u, err := url.Parse(in.TargetURL.Reveal())
	if err != nil {
		return nil, errcode.New(errcode.APIClientInvalid, "URL is not valid")
	}
	host, port := hostAndPort(u)
	pinned := in.PreResolved
	if pinned == nil || pinned.Host != host || pinned.Port != port {
		pinned, err = t.egress.ResolveAndPin(ctx, in.Caller, host, port)
		if err != nil {
			return nil, err
		}
	}
	// Agent path can never disable TLS verification (AC-09).
	insecureTLS := in.Caller == CallerUser && !in.VerifyTLS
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
		currentPin:  pinned,
		insecureTLS: insecureTLS,
		metaTarget:  pinned.MetadataWarning,
		previewCap:  previewCap,
		maxResp:     maxResp,
		startTime:   t.clk.Now(),
	}, nil
}

func hostAndPort(u *url.URL) (host, port string) {
	host = u.Hostname()
	port = u.Port()
	if port == "" {
		if strings.EqualFold(u.Scheme, "https") {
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
	tr := &http.Transport{
		ForceAttemptHTTP2: true,
		TLSClientConfig: &tls.Config{
			MinVersion:         tls.VersionTLS12,
			InsecureSkipVerify: c.insecureTLS, // #nosec G402 -- user-only per-request setting, flagged in events (AC-09).
			NextProtos:         []string{"h2", "http/1.1"},
		},
		DialContext: func(ctx context.Context, network, _ string) (net.Conn, error) {
			return dialer.DialContext(ctx, network, net.JoinHostPort(pin.IP.String(), pin.Port))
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
	if msg.Body != nil {
		defer closeQuietly(msg.Body)
	}
	return c.executeWithRedirects(ctx, msg.Action, reqURL, headers, msg.Body, msg.BodySize)
}

type hopState struct {
	method   string
	url      *url.URL
	headers  http.Header
	body     io.ReadCloser
	bodySize int64
	pin      *PinnedTarget
	jar      http.CookieJar
	sent     int64
}

func (c *httpConn) executeWithRedirects(ctx context.Context, method string, curURL *url.URL, headers http.Header, body io.ReadCloser, bodySize int64) (SentMeta, error) {
	st := &hopState{
		method:   method,
		url:      curURL,
		headers:  headers,
		body:     body,
		bodySize: bodySize,
		pin:      c.currentPin,
		jar:      c.transport.cookies.jar(c.in.WorkspaceID, c.in.EnvironmentName),
	}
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
	resp, err := c.doOneHop(ctx, st.method, st.url, st.headers, st.body, st.bodySize, st.pin, st.jar)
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
	nextURL, nextMethod, hopErr := c.prepareRedirectHop(resp, st.url, st.method, st.headers)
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
	st.url, st.method, st.pin, st.body, st.bodySize = nextURL, nextMethod, pin, nil, 0
	return SentMeta{}, false, nil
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

func (c *httpConn) doOneHop(ctx context.Context, method string, u *url.URL, headers http.Header, body io.ReadCloser, bodySize int64, pin *PinnedTarget, jar http.CookieJar) (*http.Response, error) {
	traceCtx := httptrace.WithClientTrace(ctx, c.newTrace())
	var r io.Reader
	if body != nil {
		r = body
	}
	req, err := http.NewRequestWithContext(traceCtx, method, u.String(), r)
	if err != nil {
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

func (c *httpConn) prepareRedirectHop(resp *http.Response, curURL *url.URL, curMethod string, headers http.Header) (*url.URL, string, error) {
	nextURL, err := parseRedirectLocation(curURL, resp.Header.Get("Location"))
	if err != nil {
		return nil, "", err
	}
	downgraded := strings.EqualFold(curURL.Scheme, schemeHTTPS) && strings.EqualFold(nextURL.Scheme, ProtocolHTTP)
	if downgraded && c.in.Caller == CallerAgent {
		return nil, "", errcode.New(errcode.APIClientEgressBlocked, "HTTPS to HTTP redirect downgrade is blocked for agents")
	}
	if !sameOrigin(curURL, nextURL) {
		headers.Del("Authorization")
		headers.Del("Cookie")
		headers.Del("Proxy-Authorization")
	}
	c.recordRedirectHop(resp.StatusCode, nextURL.String(), downgraded)
	nextMethod := curMethod
	if isRedirectToGET(resp.StatusCode, curMethod) {
		nextMethod = http.MethodGet
		headers.Del("Content-Type")
	}
	return nextURL, nextMethod, nil
}

func parseRedirectLocation(curURL *url.URL, loc string) (*url.URL, error) {
	if loc == "" {
		return nil, errcode.New(errcode.APIClientInvalid, "redirect response missing Location header")
	}
	if hasCRLFOrNUL(loc) {
		return nil, errcode.New(errcode.APIClientInvalid, "redirect Location contains forbidden control characters")
	}
	nextURL, err := curURL.Parse(loc)
	if err != nil {
		return nil, errcode.New(errcode.APIClientInvalid, "redirect Location is invalid")
	}
	if nextURL.Scheme != ProtocolHTTP && nextURL.Scheme != schemeHTTPS {
		return nil, errcode.New(errcode.APIClientEgressBlocked, "redirect to non-HTTP scheme is not allowed")
	}
	return nextURL, nil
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

func isRedirectToGET(status int, method string) bool {
	return status == http.StatusSeeOther || ((status == http.StatusFound || status == http.StatusMovedPermanently) && method == http.MethodPost)
}

func (c *httpConn) pinNextHop(ctx context.Context, nextURL *url.URL) (*PinnedTarget, error) {
	host, port := hostAndPort(nextURL)
	pin, err := c.transport.egress.ResolveAndPin(ctx, c.in.Caller, host, port)
	if err != nil {
		return nil, err
	}
	c.mu.Lock()
	c.currentPin = pin
	if pin.MetadataWarning {
		c.metaTarget = true
	}
	c.mu.Unlock()
	return pin, nil
}

func (c *httpConn) finishSend(resp *http.Response, method string, headers http.Header, bytesSent int64) SentMeta {
	rawHeaders := make([]KeyValue, 0, len(headers))
	for k, vals := range headers {
		rawHeaders = append(rawHeaders, KeyValue{Key: k, Value: strings.Join(vals, ", ")})
	}
	masked := c.in.Redactor.RedactHeaders(rawHeaders)
	c.mu.Lock()
	c.resp = resp
	c.bytesSent = bytesSent
	c.protoUsed = resp.Proto
	c.mu.Unlock()
	return SentMeta{
		Action:       method,
		Metadata:     masked,
		BytesSent:    bytesSent,
		ProtocolUsed: resp.Proto,
	}
}
