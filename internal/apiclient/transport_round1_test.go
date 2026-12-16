package apiclient

import (
	"bytes"
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"net/url"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

type hostResolver struct {
	mu    sync.Mutex
	hosts map[string][]net.IPAddr
	calls map[string]int
}

func (r *hostResolver) LookupIPAddr(_ context.Context, host string) ([]net.IPAddr, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.calls == nil {
		r.calls = make(map[string]int)
	}
	r.calls[host]++
	addrs, ok := r.hosts[host]
	if !ok {
		return nil, errFakeDNS
	}
	return addrs, nil
}

func (r *hostResolver) callsFor(host string) int {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.calls[host]
}

const (
	testOwnerConnA = "conn-a"
	testHostPub    = "pub.example"
	testSecretRefS = "sref"
)

func mustHTTPTransport(t *testing.T, svc *Service) *HTTPTransport {
	t.Helper()
	tr, ok := svc.transport.(*HTTPTransport)
	if !ok {
		t.Fatalf("expected *HTTPTransport, got %T", svc.transport)
	}
	return tr
}

func mustRegisterGrant(t *testing.T, svc *Service, p string) SaveGrant {
	t.Helper()
	g, err := svc.RegisterSaveGrant(&SaveGrantInput{WorkspaceID: testWSID, Owner: testOwnerConnA, Path: p})
	if err != nil {
		t.Fatalf("RegisterSaveGrant: %v", err)
	}
	return g
}

func TestAPIE08Round1RedirectsAndPinning(t *testing.T) {
	t.Parallel()
	assertIPv6TransitionClassification(t)
	assertRealSendPinsFirstIPAndAgentBlocksRedirect(t)
	assertRedirect307And308ResendBody(t)
	assertCrossOriginDropsAPIKeyAndSecretHeader(t)
	assertHeadWithGzipSucceeds(t)
}

func assertIPv6TransitionClassification(t *testing.T) {
	t.Helper()
	cases := []struct {
		addr string
		want AddressClass
	}{
		{"0.1.2.3", AddrPrivate},
		{"100.64.0.1", AddrPrivate},
		{"224.0.0.1", AddrLinkLocal},
		{"240.0.0.1", AddrPrivate},
		{"255.255.255.255", AddrPrivate},
		{"192.0.0.1", AddrPrivate},
		{"198.18.0.1", AddrPrivate},
		{"168.63.129.16", AddrMetadata},
		{"192.0.0.192", AddrMetadata},
		{"2001:db8::1", AddrPrivate},
		{"fec0::1", AddrPrivate},
		{"::ffff:10.0.0.1", AddrPrivate},
		{"::ffff:169.254.169.254", AddrMetadata},
		{"::ffff:93.184.216.34", AddrPublic},
		{"::ffff:0:10.0.0.1", AddrPrivate},
		{"::ffff:0:169.254.169.254", AddrMetadata},
		{"::ffff:0:93.184.216.34", AddrPublic},
		{"64:ff9b::a9fe:a9fe", AddrMetadata},
		{"64:ff9b:1::a9fe:a9fe", AddrMetadata},
		{"64:ff9b:1::5db8:d822", AddrPrivate},
		{"2002:a9fe:a9fe::1", AddrMetadata},
		{"2002:0a00:0001::1", AddrPrivate},
		{"::169.254.169.254", AddrMetadata},
		{"2001::1", AddrPrivate},
		{"fe80::5efe:10.0.0.1", AddrPrivate},
		{"2001:4860::5efe:169.254.169.254", AddrMetadata},
		{"2001:4860::200:5efe:10.0.0.1", AddrPrivate},
		{"2001:4860::5efe:93.184.216.34", AddrPublic},
		{"fd00:ec2::254%eth0", AddrMetadata},
		{"fe80::1%lo0", AddrLinkLocal},
		{"fd00:ec2::254", AddrMetadata},
		{"93.184.216.34", AddrPublic},
		{"2606:2800:220:1:248:1893:25c8:1946", AddrPublic},
	}
	for _, tc := range cases {
		if got := ClassifyAddr(netip.MustParseAddr(tc.addr)); got != tc.want {
			t.Fatalf("ClassifyAddr(%s) = %s, want %s", tc.addr, got, tc.want)
		}
	}
	if dec := CheckEgressAddress(CallerKind("bogus"), netip.MustParseAddr("93.184.216.34")); dec.Allowed {
		t.Fatalf("unknown caller must be denied")
	}
}

func assertRealSendPinsFirstIPAndAgentBlocksRedirect(t *testing.T) {
	t.Helper()
	var hits atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		hits.Add(1)
		switch r.URL.Path {
		case "/to-loop-host":
			http.Redirect(w, r, "http://loop.example:9/x", http.StatusFound)
		case "/to-priv-ip":
			http.Redirect(w, r, "http://10.0.0.1/x", http.StatusFound)
		default:
			w.WriteHeader(http.StatusOK)
		}
	}))
	t.Cleanup(srv.Close)
	srvURL, err := url.Parse(srv.URL)
	if err != nil {
		t.Fatalf("url.Parse: %v", err)
	}
	res := &hostResolver{hosts: map[string][]net.IPAddr{
		testHostPub:    {{IP: net.ParseIP("93.184.216.34")}},
		"loop.example": {{IP: net.ParseIP("127.0.0.1")}},
	}}
	svc, _ := newTransportTestService(t, &Options{Resolver: res})
	var mu sync.Mutex
	var dialedAddrs []string
	baseDialer := &net.Dialer{}
	mustHTTPTransport(t, svc).dialFn = func(ctx context.Context, network, addr string) (net.Conn, error) {
		mu.Lock()
		dialedAddrs = append(dialedAddrs, addr)
		mu.Unlock()
		return baseDialer.DialContext(ctx, network, srvURL.Host)
	}
	assertFirstPinUsed(t, svc, res, srvURL.Port(), &hits, &mu, &dialedAddrs)
	assertAgentRedirectBlocked(t, svc, res, srvURL.Port(), &hits)
	assertAgentHTTPSDowngradeBlocked(t)
}

func assertFirstPinUsed(t *testing.T, svc *Service, res *hostResolver, port string, hits *atomic.Int32, mu *sync.Mutex, dialed *[]string) {
	t.Helper()
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConn1, Caller: CallerAgent, InlineRequest: &Request{
			Schema: 1, Name: "pin", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "http://pub.example:" + port + "/ok"},
		},
	}, func(ExchangeEvent) error { return nil })
	if err != nil {
		t.Fatalf("pinned send failed: %v", err)
	}
	if calls := res.callsFor(testHostPub); calls != 1 {
		t.Fatalf("resolver calls for %s = %d, want 1", testHostPub, calls)
	}
	if hits.Load() != 1 {
		t.Fatalf("server hits = %d, want 1", hits.Load())
	}
	mu.Lock()
	firstDial := (*dialed)[0]
	mu.Unlock()
	if !strings.HasPrefix(firstDial, "93.184.216.34:") {
		t.Fatalf("dialed %q, want pinned 93.184.216.34", firstDial)
	}
}

func assertAgentRedirectBlocked(t *testing.T, svc *Service, res *hostResolver, port string, hits *atomic.Int32) {
	t.Helper()
	for _, tc := range []struct {
		name string
		path string
	}{
		{"host-to-loopback", "/to-loop-host"},
		{"literal-private-ip", "/to-priv-ip"},
	} {
		beforeHits := hits.Load()
		err := svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, Owner: testOwnerConn1, Caller: CallerAgent, InlineRequest: &Request{
				Schema: 1, Name: tc.name, Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: "http://pub.example:" + port + tc.path},
			},
		}, func(ExchangeEvent) error { return nil })
		if errcode.CodeOf(err) != errcode.APIClientEgressBlocked {
			t.Fatalf("%s = %v, want apiclient.egress_blocked", tc.name, err)
		}
		if hits.Load() != beforeHits+1 {
			t.Fatalf("%s server hits = %d, want %d (first hop reached server, redirect hop blocked)", tc.name, hits.Load(), beforeHits+1)
		}
	}
	if res.callsFor("loop.example") != 1 {
		t.Fatalf("expected loop.example to be resolved once at redirect hop, got %d", res.callsFor("loop.example"))
	}
}

func assertAgentHTTPSDowngradeBlocked(t *testing.T) {
	t.Helper()
	var hits atomic.Int32
	tlsSrv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		hits.Add(1)
		http.Redirect(w, r, "http://pub.example/plain", http.StatusFound)
	}))
	t.Cleanup(tlsSrv.Close)
	u, err := url.Parse(tlsSrv.URL)
	if err != nil {
		t.Fatalf("url.Parse: %v", err)
	}
	res := &hostResolver{hosts: map[string][]net.IPAddr{testHostPub: {{IP: net.ParseIP("93.184.216.34")}}}}
	svc, _ := newTransportTestService(t, &Options{Resolver: res})
	baseDialer := &net.Dialer{}
	tr := mustHTTPTransport(t, svc)
	tr.dialFn = func(ctx context.Context, network, _ string) (net.Conn, error) {
		return baseDialer.DialContext(ctx, network, u.Host)
	}
	err = svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConn1, Caller: CallerAgent, InlineRequest: &Request{
			Schema: 1, Name: "agent-https-downgrade", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "https://pub.example:" + u.Port() + "/"},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) == "" {
		t.Fatalf("expected error for agent HTTPS test, got nil")
	}
	// When TLS cert is trusted (verify via same-origin pinned cert or TLS failure is not the reason), verify downgrade directly:
	if errcode.CodeOf(err) == errcode.APIClientTLSFailed {
		// Expected with httptest self-signed cert since agent cannot disable VerifyTLS;
		// exercise HTTPS->HTTP redirect stop directly via httpConn.prepareRedirectHop on CallerAgent.
		conn := &httpConn{transport: tr, in: &TransportOpenInput{Caller: CallerAgent}}
		fromU, parseErr := url.Parse("https://pub.example/start")
		if parseErr != nil {
			t.Fatalf("url.Parse: %v", parseErr)
		}
		resp := &http.Response{StatusCode: http.StatusFound, Header: http.Header{"Location": {"http://pub.example/plain"}}}
		if _, _, hopErr := conn.prepareRedirectHop(resp, &hopState{url: fromU, method: http.MethodGet}); errcode.CodeOf(hopErr) != errcode.APIClientEgressBlocked {
			t.Fatalf("agent HTTPS->HTTP downgrade = %v, want apiclient.egress_blocked", hopErr)
		}
	}
}

func assertRedirect307And308ResendBody(t *testing.T) {
	t.Helper()
	var gotMethod, gotBody, gotCT string
	var mu sync.Mutex
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/r307":
			http.Redirect(w, r, "/dest", http.StatusTemporaryRedirect)
		case "/r308":
			http.Redirect(w, r, "/dest", http.StatusPermanentRedirect)
		case "/dest":
			b, err := io.ReadAll(r.Body)
			if err != nil {
				http.Error(w, "bad body", http.StatusInternalServerError)
				return
			}
			mu.Lock()
			gotMethod, gotBody, gotCT = r.Method, string(b), r.Header.Get("Content-Type")
			mu.Unlock()
			w.WriteHeader(http.StatusOK)
		}
	}))
	t.Cleanup(srv.Close)

	svc, _ := newTransportTestService(t, &Options{})
	seedEnv(t, svc, &Environment{Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev})
	for _, p := range []string{"/r307", "/r308"} {
		err := svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, InlineRequest: &Request{
				Schema: 1, Name: "resend", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodPost, URL: srv.URL + p, Body: &Body{Kind: BodyJSON, Text: `{"k":1}`}},
			},
		}, func(ExchangeEvent) error { return nil })
		if err != nil {
			t.Fatalf("Send %s: %v", p, err)
		}
		mu.Lock()
		m, b, ct := gotMethod, gotBody, gotCT
		mu.Unlock()
		if m != http.MethodPost || b != `{"k":1}` || ct != "application/json" {
			t.Fatalf("%s got method=%q body=%q ct=%q, want POST {\"k\":1} application/json", p, m, b, ct)
		}
	}
}

func assertCrossOriginDropsAPIKeyAndSecretHeader(t *testing.T) {
	t.Helper()
	var (
		mu                               sync.Mutex
		gotHeaderA, seenCustom, gotProxy string
	)
	dest := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		gotHeaderA = r.Header.Get("X-Api-Key")
		seenCustom = r.Header.Get("X-Custom-Sec")
		gotProxy = r.Header.Get("Proxy-Authorization")
		mu.Unlock()
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(dest.Close)
	src := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, dest.URL, http.StatusFound)
	}))
	t.Cleanup(src.Close)

	secrets := &countingSecretPort{values: map[string]string{"kref": "apikey-secret-999", testSecretRefS: "custom-secret-888"}}
	bindings := newFakeBindingStore()
	approveDevBinding(t, bindings, "api_key", "kref")
	approveDevBinding(t, bindings, "csec", testSecretRefS)
	svc, _ := newTransportTestService(t, &Options{Secrets: secrets, SecretBindings: bindings})
	seedEnv(t, svc, &Environment{
		Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev,
		Variables: []EnvVariable{
			{Name: "api_key", Secret: true, SecretRef: "kref", SecretScope: testScopeWorkspace},
			{Name: "csec", Secret: true, SecretRef: testSecretRefS, SecretScope: testScopeWorkspace},
			{Name: "proxy_val", Value: "Negotiate public-token-123"},
		},
	})
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, InlineRequest: &Request{
			Schema: 1, Name: "strip", Protocol: ProtocolHTTP,
			Auth: &Auth{Type: AuthAPIKey, APIKeyIn: "header", APIKeyName: "X-Api-Key", APIKeyValue: "{{api_key}}"}, // #nosec G101 -- template placeholder.
			Target: &HTTPTarget{
				Method: http.MethodGet, URL: src.URL,
				Headers: []KeyValue{
					{Key: "X-Custom-Sec", Value: "{{csec}}"},
					{Key: "Proxy-Authorization", Value: "{{proxy_val}}"},
				},
			},
		},
	}, func(ExchangeEvent) error { return nil })
	if err != nil {
		t.Fatalf("cross-origin strip send: %v", err)
	}
	mu.Lock()
	hA, hC, hP := gotHeaderA, seenCustom, gotProxy
	mu.Unlock()
	if hA != "" || hC != "" || hP != "" {
		t.Fatalf("cross-origin leaked headers: X-Api-Key=%q X-Custom-Sec=%q Proxy-Authorization=%q", hA, hC, hP)
	}
}

func assertHeadWithGzipSucceeds(t *testing.T) {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Encoding", encGzip)
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(srv.Close)
	svc, _ := newTransportTestService(t, &Options{})
	if err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, InlineRequest: &Request{
			Schema: 1, Name: "head-gz", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodHead, URL: srv.URL},
		},
	}, func(ExchangeEvent) error { return nil }); err != nil {
		t.Fatalf("HEAD with Content-Encoding: gzip failed: %v", err)
	}
}

func TestAPIE09ServerBombsAndIdentityCap(t *testing.T) {
	t.Parallel()
	bombs := map[string][]byte{
		encDeflate: compressPayload(t, encDeflate, bytes.Repeat([]byte("0"), 256*1024)),
		"br":       compressPayload(t, "br", bytes.Repeat([]byte("0"), 256*1024)),
		encZstd:    compressPayload(t, encZstd, bytes.Repeat([]byte("0"), 256*1024)),
		encGzip:    append(compressPayload(t, encGzip, bytes.Repeat([]byte("0"), 128*1024)), compressPayload(t, encGzip, bytes.Repeat([]byte("0"), 128*1024))...),
	}
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/identity-big" {
			w.WriteHeader(http.StatusOK)
			if _, err := w.Write(bytes.Repeat([]byte("A"), 8192)); err != nil {
				return
			}
			return
		}
		enc := strings.TrimPrefix(r.URL.Path, "/")
		w.Header().Set("Content-Encoding", enc)
		w.WriteHeader(http.StatusOK)
		if _, err := w.Write(bombs[enc]); err != nil {
			return
		}
	}))
	t.Cleanup(srv.Close)

	svc, _ := newTransportTestService(t, &Options{})
	for enc := range bombs {
		err := svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, InlineRequest: &Request{
				Schema: 1, Name: "bomb-" + enc, Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL + "/" + enc},
			},
		}, func(ExchangeEvent) error { return nil })
		if errcode.CodeOf(err) != errcode.APIClientDecompressionBomb {
			t.Fatalf("server bomb %s err = %v, want apiclient.decompression_bomb", enc, err)
		}
	}

	capSvc, _ := newTransportTestService(t, &Options{MaxResponseBytes: 4096})
	idErr := capSvc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, InlineRequest: &Request{
			Schema: 1, Name: "identity-cap", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL + "/identity-big"},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(idErr) != errcode.APIClientLimitExceeded {
		t.Fatalf("identity cap through Send = %v, want apiclient.limit_exceeded", idErr)
	}
}

func TestAPIE10AgentTLSStrictAndHTTP2(t *testing.T) {
	t.Parallel()
	tlsSrv := httptest.NewUnstartedServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
	}))
	tlsSrv.EnableHTTP2 = true
	tlsSrv.StartTLS()
	t.Cleanup(tlsSrv.Close)

	u, err := url.Parse(tlsSrv.URL)
	if err != nil {
		t.Fatalf("url.Parse: %v", err)
	}
	res := &fakeResolver{answers: [][]net.IPAddr{{{IP: net.ParseIP("93.184.216.34")}}}}
	svc, _ := newTransportTestService(t, &Options{Resolver: res})
	baseDialer := &net.Dialer{}
	mustHTTPTransport(t, svc).dialFn = func(ctx context.Context, network, _ string) (net.Conn, error) {
		return baseDialer.DialContext(ctx, network, u.Host)
	}

	noVerify := false
	err = svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConn1, Caller: CallerAgent, InlineRequest: &Request{
			Schema: 1, Name: "agent-tls", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "https://pub.example:" + u.Port() + "/", Settings: &HTTPSettings{VerifyTLS: &noVerify}},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientTLSFailed {
		t.Fatalf("agent insecure TLS = %v, want apiclient.tls_failed (not egress_blocked)", err)
	}

	userSvc, _ := newTransportTestService(t, &Options{})
	req := &Request{
		Schema: 1, Name: "h2", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: tlsSrv.URL, Settings: &HTTPSettings{VerifyTLS: &noVerify}},
	}
	tok := fetchWarningToken(t, userSvc, &SendInput{WorkspaceID: testWSID, Owner: testOwnerConn1, InlineRequest: req})
	var proto string
	err = userSvc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConn1, WarningConfirmationToken: tok, InlineRequest: req,
	}, func(ev ExchangeEvent) error {
		if ev.Connected != nil {
			proto = ev.Connected.ProtocolUsed
		}
		return nil
	})
	if err != nil || proto != "HTTP/2.0" {
		t.Fatalf("HTTP/2 ALPN = (proto=%q, err=%v), want HTTP/2.0", proto, err)
	}
}

func TestAPIE11SaveGrantsWarningTokensAndRoots(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 16, 0, 0, 0, 0, time.UTC))
	svc, _ := newTransportTestService(t, &Options{Clock: clk})
	assertSaveGrantRules(t, svc, clk)
	assertWarningTokenRulesThroughSend(t, svc, clk)
	assertTwoRootSecretBindings(t)
	assertVaultLockClearsPendingAndCancels(t, svc, clk)
	assertClientDisconnectCancel(t, svc)
}

func assertSaveGrantRules(t *testing.T, svc *Service, clk *clock.Fake) {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
		if _, err := io.WriteString(w, "payload"); err != nil {
			return
		}
	}))
	t.Cleanup(srv.Close)
	sendWithGrant := func(owner, tok string) error {
		return svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, Owner: owner, SaveGrantToken: tok, InlineRequest: &Request{
				Schema: 1, Name: "grant", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL},
			},
		}, func(ExchangeEvent) error { return nil })
	}

	dir := t.TempDir()
	p := filepath.Join(dir, "out.bin")
	g1 := mustRegisterGrant(t, svc, p)
	if err := sendWithGrant("conn-b", g1.Token); errcode.CodeOf(err) != errcode.APIClientSaveGrantInvalid {
		t.Fatalf("foreign owner Send = %v, want apiclient.save_grant_invalid", err)
	}
	g2 := mustRegisterGrant(t, svc, p)
	if err := sendWithGrant(testOwnerConnA, g2.Token); err != nil {
		t.Fatalf("valid Send with save grant: %v", err)
	}
	if err := sendWithGrant(testOwnerConnA, g2.Token); errcode.CodeOf(err) != errcode.APIClientSaveGrantInvalid {
		t.Fatalf("reused grant Send = %v, want apiclient.save_grant_invalid", err)
	}
	g3 := mustRegisterGrant(t, svc, filepath.Join(dir, "exp.bin"))
	clk.Advance(SaveGrantTTL + time.Second)
	if err := sendWithGrant(testOwnerConnA, g3.Token); errcode.CodeOf(err) != errcode.APIClientSaveGrantInvalid {
		t.Fatalf("expired grant Send = %v, want apiclient.save_grant_invalid", err)
	}
	g4 := mustRegisterGrant(t, svc, p) // p already exists, OverwriteAllowed is false
	if err := sendWithGrant(testOwnerConnA, g4.Token); errcode.CodeOf(err) != errcode.APIClientSavePathInvalid {
		t.Fatalf("overwrite=false Send = %v, want apiclient.save_path_invalid", err)
	}
}

func sendWithWarningToken(t *testing.T, svc *Service, owner, tok string, r *Request) (bool, error) {
	t.Helper()
	var warned bool
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: owner, WarningConfirmationToken: tok, InlineRequest: r,
	}, func(ev ExchangeEvent) error {
		if ev.Kind == EventWarningRequired {
			warned = true
		}
		return nil
	})
	return warned, err
}

func assertWarningTokenRulesThroughSend(t *testing.T, svc *Service, clk *clock.Fake) {
	t.Helper()
	var hits atomic.Int32
	tlsSrv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		hits.Add(1)
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(tlsSrv.Close)
	noVerify := false
	req := &Request{
		Schema: 1, Name: "warn-tok", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: tlsSrv.URL + "/a", Settings: &HTTPSettings{VerifyTLS: &noVerify}},
	}
	tok1 := fetchWarningToken(t, svc, &SendInput{WorkspaceID: testWSID, Owner: testOwnerConnA, InlineRequest: req})
	if warned, err := sendWithWarningToken(t, svc, "conn-b", tok1, req); err != nil || !warned {
		t.Fatalf("foreign-owner warning token = (warned=%v, err=%v), want re-warn", warned, err)
	}
	changedReq := &Request{
		Schema: 1, Name: "warn-tok", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: tlsSrv.URL + "/changed", Settings: &HTTPSettings{VerifyTLS: &noVerify}},
	}
	if warned, err := sendWithWarningToken(t, svc, testOwnerConnA, tok1, changedReq); err != nil || !warned {
		t.Fatalf("changed-digest warning token = (warned=%v, err=%v), want re-warn", warned, err)
	}
	if warned, err := sendWithWarningToken(t, svc, testOwnerConnA, tok1, req); err != nil || warned {
		t.Fatalf("valid warning token = (warned=%v, err=%v), want ok", warned, err)
	}
	if warned, err := sendWithWarningToken(t, svc, testOwnerConnA, tok1, req); err != nil || !warned {
		t.Fatalf("reused warning token = (warned=%v, err=%v), want re-warn", warned, err)
	}
	tok2 := fetchWarningToken(t, svc, &SendInput{WorkspaceID: testWSID, Owner: testOwnerConnA, InlineRequest: req})
	clk.Advance(WarningTokenTTL + time.Second)
	if warned, err := sendWithWarningToken(t, svc, testOwnerConnA, tok2, req); err != nil || !warned {
		t.Fatalf("expired warning token = (warned=%v, err=%v), want re-warn", warned, err)
	}
	if hits.Load() != 1 {
		t.Fatalf("server hits = %d, want 1 (only valid token reached server)", hits.Load())
	}
}

func assertTwoRootSecretBindings(t *testing.T) {
	t.Helper()
	bindings := newFakeBindingStore()
	if err := bindings.ApproveSecretBinding(t.Context(), &SecretBinding{
		WorkspaceID: testWSID, RootName: "root-a", EnvironmentName: testEnvDev, VariableName: testVarToken, SecretRef: "r1", SecretScope: testScopeWorkspace,
	}); err != nil {
		t.Fatalf("approve root-a: %v", err)
	}
	env := &Environment{
		Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev,
		Variables: []EnvVariable{{Name: testVarToken, Secret: true, SecretRef: "r1", SecretScope: testScopeWorkspace}},
	}
	disp := &DisplayView{URL: "https://api.example.com", SecretVariables: []string{testVarToken}}
	if err := CheckSecretBindings(t.Context(), testWSID, "root-a", testEnvDev, env, disp, bindings); err != nil {
		t.Fatalf("root-a positive control check = %v, want nil", err)
	}
	err := CheckSecretBindings(t.Context(), testWSID, "root-b", testEnvDev, env, disp, bindings)
	var sbErr *SecretBindingError
	if errcode.CodeOf(err) != errcode.APIClientSecretBindingUnapproved || !errors.As(err, &sbErr) || len(sbErr.Bindings) != 1 || sbErr.Bindings[0].Root != "root-b" {
		t.Fatalf("root-b check = %v (%T), want SecretBindingError for root-b", err, err)
	}
}

func assertVaultLockClearsPendingAndCancels(t *testing.T, svc *Service, clk *clock.Fake) {
	t.Helper()
	p := filepath.Join(t.TempDir(), "lock-clear.bin")
	pendingGrant := mustRegisterGrant(t, svc, p)
	noVerify := false
	tlsReq := &Request{
		Schema: 1, Name: "lock-warn", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: "https://127.0.0.1:1/x", Settings: &HTTPSettings{VerifyTLS: &noVerify}},
	}
	pendingWarn := fetchWarningToken(t, svc, &SendInput{WorkspaceID: testWSID, Owner: testOwnerConnA, InlineRequest: tlsReq})

	entered := make(chan struct{})
	release := make(chan struct{})
	hangSrv := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) {
		close(entered)
		select {
		case <-release:
		case <-r.Context().Done():
		}
	}))
	t.Cleanup(func() { close(release); hangSrv.Close() })
	errCh := make(chan error, 1)
	task := supervise.Go(t.Context(), "test-vault-lock-cancel", func(tctx context.Context) error {
		errCh <- svc.Send(tctx, &SendInput{
			WorkspaceID: testWSID, Owner: testOwnerConn1, InlineRequest: &Request{
				Schema: 1, Name: "hang", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: hangSrv.URL},
			},
		}, func(ExchangeEvent) error { return nil })
		return nil
	})
	testutil.Await(t, entered)
	svc.OnVaultLock()
	if gotErr := testutil.Await(t, errCh); errcode.CodeOf(gotErr) != errcode.APIClientCanceled {
		t.Fatalf("vault lock cancel err = %v, want apiclient.canceled", gotErr)
	}
	if werr := task.Wait(); werr != nil {
		t.Fatalf("task.Wait: %v", werr)
	}
	if _, err := svc.grants.spend(pendingGrant.Token, testOwnerConnA, testWSID, clk.Now()); errcode.CodeOf(err) != errcode.APIClientSaveGrantInvalid {
		t.Fatalf("pending save grant survived OnVaultLock: %v", err)
	}
	if warned, err := func() (bool, error) {
		var w bool
		e := svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, Owner: testOwnerConnA, WarningConfirmationToken: pendingWarn, InlineRequest: tlsReq,
		}, func(ev ExchangeEvent) error {
			if ev.Kind == EventWarningRequired {
				w = true
			}
			return nil
		})
		return w, e
	}(); err != nil || !warned {
		t.Fatalf("pending warning token survived OnVaultLock: warned=%v err=%v", warned, err)
	}
}

func assertClientDisconnectCancel(t *testing.T, svc *Service) {
	t.Helper()
	entered := make(chan struct{})
	release := make(chan struct{})
	hangSrv := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) {
		close(entered)
		select {
		case <-release:
		case <-r.Context().Done():
		}
	}))
	t.Cleanup(func() { close(release); hangSrv.Close() })

	clientCtx, disconnect := context.WithCancel(t.Context())
	defer disconnect()
	errCh := make(chan error, 1)
	task := supervise.Go(t.Context(), "test-client-disconnect", func(_ context.Context) error {
		errCh <- svc.Send(clientCtx, &SendInput{
			WorkspaceID: testWSID, Owner: testOwnerConn1, InlineRequest: &Request{
				Schema: 1, Name: "disconnect", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: hangSrv.URL},
			},
		}, func(ExchangeEvent) error { return nil })
		return nil
	})
	testutil.Await(t, entered)
	disconnect()
	if gotErr := testutil.Await(t, errCh); errcode.CodeOf(gotErr) != errcode.APIClientCanceled {
		t.Fatalf("client disconnect err = %v, want apiclient.canceled", gotErr)
	}
	if werr := task.Wait(); werr != nil {
		t.Fatalf("task.Wait: %v", werr)
	}
	svc.sendMu.Lock()
	inflight := svc.wsInflight[testWSID]
	svc.sendMu.Unlock()
	if inflight != 0 {
		t.Fatalf("wsInflight after client disconnect = %d, want 0", inflight)
	}
}
