package argocd

import (
	"bytes"
	"context"
	"crypto/tls"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/url"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

const (
	// requestTimeout bounds one HTTP exchange (§12).
	requestTimeout = 15 * time.Second
	// maxRedirects bounds the redirects one request follows.
	maxRedirects = 10
	// maxBodyBytes bounds a response body; an application list of a large
	// server is the biggest thing read.
	maxBodyBytes = 32 << 20
	// maxProbeBytes bounds the public settings and version bodies.
	maxProbeBytes = 1 << 20
)

// Endpoint names the ArgoCD paths the client may call with a token. The set is
// closed and opaque, so no caller can aim an authenticated request at another
// path or host.
type Endpoint int

const (
	// EndpointUserinfo is GET /api/v1/session/userinfo.
	EndpointUserinfo Endpoint = iota + 1
	// EndpointApplications is GET /api/v1/applications.
	EndpointApplications
)

func (e Endpoint) path() string {
	switch e {
	case EndpointUserinfo:
		return "/api/v1/session/userinfo"
	case EndpointApplications:
		return "/api/v1/applications"
	}
	return ""
}

// client talks to one ArgoCD server. It follows redirects only inside the
// origin of base, never downgrades https to http and never logs a header value.
type client struct {
	base string
	http *http.Client
	red  *Redactor
	log  *slog.Logger
	clk  clock.Clock
}

func newClient(base string, insecure bool, roots *x509.CertPool, red *Redactor, log *slog.Logger, clk clock.Clock) *client {
	tr := &http.Transport{
		Proxy: http.ProxyFromEnvironment,
		// A new transport per client: keep-alives would leave an idle
		// connection and its goroutines behind when the client is dropped.
		DisableKeepAlives:     true,
		TLSClientConfig:       &tls.Config{MinVersion: tls.VersionTLS12, RootCAs: roots, InsecureSkipVerify: insecure}, // #nosec G402 -- tls_insecure is an explicit, visible profile setting (ARGO-12)
		TLSHandshakeTimeout:   requestTimeout,
		ResponseHeaderTimeout: requestTimeout,
	}
	c := &client{base: base, red: red, log: log, clk: clk}
	c.http = &http.Client{Transport: tr, Timeout: requestTimeout, CheckRedirect: c.checkRedirect}
	return c
}

func originOf(u *url.URL) string {
	return canonicalOrigin(strings.ToLower(u.Scheme), strings.ToLower(u.Hostname()), u.Port())
}

// requireOwnPath refuses a path that is not an absolute path on the base origin:
// a missing slash or a userinfo trick would send the token to another host.
func (c *client) requireOwnPath(path string) error {
	if !strings.HasPrefix(path, "/") || strings.HasPrefix(path, "//") {
		return errcode.New(errcode.ArgoCDInvalidProfile, "the request path is not an absolute path")
	}
	u, err := url.Parse(c.base + path)
	if err != nil || u.User != nil || originOf(u) != c.base {
		return errcode.New(errcode.ArgoCDInvalidProfile, "the request path leaves the base URL")
	}
	return nil
}

// checkRedirect keeps every hop inside the profile's origin (ARGO-14). A hop to
// another origin, or from https to http, ends the request before anything is
// sent there; Authorization therefore never leaves the origin it was meant for.
func (c *client) checkRedirect(req *http.Request, via []*http.Request) error {
	if len(via) >= maxRedirects {
		return errcode.New(errcode.ArgoCDRedirectBlocked, "too many redirects")
	}
	prev := via[len(via)-1].URL
	if prev.Scheme == schemeHTTPS && req.URL.Scheme != schemeHTTPS {
		return errcode.New(errcode.ArgoCDRedirectBlocked, "a redirect from https to http was refused")
	}
	if originOf(req.URL) != originOf(prev) || originOf(req.URL) != c.base {
		req.Header.Del("Authorization")
		return errcode.New(errcode.ArgoCDRedirectBlocked, "a redirect left the base URL and was not followed")
	}
	return nil
}

// do sends one request. token may be empty. It returns the status and the
// bounded body; a non-2xx status is the caller's to judge.
func (c *client) do(ctx context.Context, method, path string, body []byte, token redact.Secret) (int, []byte, error) {
	if err := c.requireOwnPath(path); err != nil {
		return 0, nil, err
	}
	req, err := http.NewRequestWithContext(ctx, method, c.base+path, bytes.NewReader(body))
	if err != nil {
		return 0, nil, errcode.New(errcode.ArgoCDInvalidProfile, "the request could not be built")
	}
	req.Header.Set("Accept", "application/json")
	req.Header.Set("User-Agent", "fugue")
	if len(body) > 0 {
		req.Header.Set("Content-Type", "application/json")
	}
	if !token.IsZero() {
		req.Header.Set("Authorization", "Bearer "+token.Reveal())
	}
	start := c.clk.Now()
	resp, err := c.http.Do(req)
	if err != nil {
		return 0, nil, classify(ctx, err)
	}
	defer func() {
		if closeErr := resp.Body.Close(); closeErr != nil {
			c.log.DebugContext(ctx, "argocd close body", "error_code", string(errcode.Internal))
		}
	}()
	limit := int64(maxBodyBytes)
	if token.IsZero() {
		limit = maxProbeBytes
	}
	data, err := io.ReadAll(io.LimitReader(resp.Body, limit+1))
	if err != nil {
		return 0, nil, classify(ctx, err)
	}
	if int64(len(data)) > limit {
		return 0, nil, errcode.New(errcode.ArgoCDRequestFailed, "the response is too large")
	}
	// Only header names are logged, and only after the sensitive ones are
	// stripped; a value could carry a cookie or a token.
	names := make([]string, 0, len(resp.Header))
	for k := range StripSensitiveHeaders(resp.Header) {
		names = append(names, k)
	}
	c.log.DebugContext(ctx, "argocd request", "method", method, "path", c.red.Redact(path),
		"status", resp.StatusCode, "header_names", names, "elapsed_ms", c.clk.Now().Sub(start).Milliseconds())
	return resp.StatusCode, data, nil
}

// statusError turns an unexpected HTTP status into a coarse class, so a caller
// can tell a refusal that will not change from a rate limit or a server fault.
func statusError(status int) error {
	switch {
	case status == http.StatusTooManyRequests:
		return errcode.New(errcode.ArgoCDRateLimited, "the server answered 429")
	case status >= 500:
		return errcode.New(errcode.ArgoCDServerError, "the server answered with a 5xx status")
	case status >= 400:
		return errcode.New(errcode.ArgoCDClientError, "the server refused the request")
	}
	return errcode.New(errcode.ArgoCDRequestFailed, "the server answered with an unexpected status")
}

// classify maps a transport failure to a code. The text of err is never kept: a
// proxy or a server can put anything in it.
func classify(ctx context.Context, err error) error {
	var coded *errcode.Error
	if errors.As(err, &coded) {
		return coded
	}
	var (
		certErr   *tls.CertificateVerificationError
		unknownCA x509.UnknownAuthorityError
		hostErr   x509.HostnameError
		invalid   x509.CertificateInvalidError
		recordErr tls.RecordHeaderError
		netErr    net.Error
	)
	switch {
	case errors.Is(ctx.Err(), context.Canceled):
		return errcode.New(errcode.Canceled, "the request was canceled")
	case errors.As(err, &certErr), errors.As(err, &unknownCA), errors.As(err, &hostErr), errors.As(err, &invalid), errors.As(err, &recordErr):
		return errcode.New(errcode.ArgoCDTLSFailed, "the TLS handshake failed; check the server certificate and its CA")
	case errors.Is(err, context.DeadlineExceeded), errors.As(err, &netErr) && netErr.Timeout():
		return errcode.New(errcode.ArgoCDTimeout, "the server did not answer in time")
	default:
		return errcode.New(errcode.ArgoCDConnectFailed, "the server could not be reached")
	}
}

// settings is the part of GET /api/v1/settings the probe reads.
type settings struct {
	OIDCConfig         *json.RawMessage `json:"oidcConfig"`
	DexConfig          *json.RawMessage `json:"dexConfig"`
	UserLoginsDisabled bool             `json:"userLoginsDisabled"`
}

// probe reads the two public endpoints and tells an SSO server from a
// local-only one (ARGO-E01).
func (c *client) probe(ctx context.Context) (ProbeResult, error) {
	status, data, err := c.do(ctx, http.MethodGet, "/api/v1/settings", nil, redact.Secret{})
	if err != nil {
		return ProbeResult{}, err
	}
	if status != http.StatusOK {
		return ProbeResult{}, statusError(status)
	}
	var s settings
	if jsonErr := json.Unmarshal(data, &s); jsonErr != nil {
		return ProbeResult{}, errcode.New(errcode.ArgoCDRequestFailed, "the settings answer is not JSON")
	}
	out := ProbeResult{SSO: s.OIDCConfig != nil || s.DexConfig != nil, Local: !s.UserLoginsDisabled}
	status, data, err = c.do(ctx, http.MethodGet, "/api/version", nil, redact.Secret{})
	if err != nil {
		return ProbeResult{}, err
	}
	if status == http.StatusOK {
		var v struct {
			Version string `json:"Version"`
		}
		if json.Unmarshal(data, &v) == nil && utf8.RuneCountInString(v.Version) <= 64 && printable(v.Version) {
			out.Version = v.Version
		}
	}
	return out, nil
}

// login runs POST /api/v1/session and returns the JWT. A refusal is
// argocd.auth_failed; the server's text is dropped.
func (c *client) login(ctx context.Context, username string, password redact.Secret) (redact.Secret, error) {
	body, err := json.Marshal(map[string]string{"username": username, "password": password.Reveal()})
	if err != nil {
		return redact.Secret{}, errcode.New(errcode.Internal, "the login request could not be encoded")
	}
	defer clear(body)
	status, data, err := c.do(ctx, http.MethodPost, "/api/v1/session", body, redact.Secret{})
	if err != nil {
		return redact.Secret{}, err
	}
	switch {
	case status == http.StatusUnauthorized || status == http.StatusForbidden:
		return redact.Secret{}, errcode.New(errcode.ArgoCDAuthFailed, "the server refused the username or password")
	case status != http.StatusOK:
		return redact.Secret{}, statusError(status)
	}
	var out struct {
		Token string `json:"token"`
	}
	if err := json.Unmarshal(data, &out); err != nil || out.Token == "" {
		return redact.Secret{}, errcode.New(errcode.ArgoCDRequestFailed, "the login answer carries no token")
	}
	return redact.NewSecret(out.Token), nil
}

// jwtExpiry reads the exp claim of a JWT only to know when it lapses; nothing
// else in the token is trusted. The zero time means no usable claim.
func jwtExpiry(token redact.Secret) time.Time {
	parts := strings.Split(token.Reveal(), ".")
	if len(parts) != 3 {
		return time.Time{}
	}
	raw, err := base64.RawURLEncoding.DecodeString(parts[1])
	if err != nil {
		return time.Time{}
	}
	var claims struct {
		Exp int64 `json:"exp"`
	}
	if json.Unmarshal(raw, &claims) != nil || claims.Exp <= 0 {
		return time.Time{}
	}
	return time.Unix(claims.Exp, 0).UTC()
}
