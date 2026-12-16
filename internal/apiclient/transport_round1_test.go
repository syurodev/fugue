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
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

const testOwnerConnA = "conn-a"

func mustHTTPTransport(t *testing.T, svc *Service) *HTTPTransport {
	t.Helper()
	tr, ok := svc.transport.(*HTTPTransport)
	if !ok {
		t.Fatalf("expected *HTTPTransport, got %T", svc.transport)
	}
	return tr
}

func mustRegisterGrant(t *testing.T, svc *Service, owner, p string) SaveGrant {
	t.Helper()
	g, err := svc.RegisterSaveGrant(&SaveGrantInput{WorkspaceID: testWSID, Owner: owner, Path: p})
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
		{"64:ff9b::a9fe:a9fe", AddrMetadata},
		{"64:ff9b:1::a9fe:a9fe", AddrMetadata},
		{"64:ff9b:1::5db8:d822", AddrPrivate},
		{"2002:a9fe:a9fe::1", AddrMetadata},
		{"2002:0a00:0001::1", AddrPrivate},
		{"::169.254.169.254", AddrMetadata},
		{"2001::1", AddrPrivate},
		{"fd00:ec2::254%eth0", AddrMetadata},
		{"93.184.216.34", AddrPublic},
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
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/to-loop" {
			http.Redirect(w, r, "http://127.0.0.1:9/x", http.StatusFound)
			return
		}
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(srv.Close)
	srvURL, err := url.Parse(srv.URL)
	if err != nil {
		t.Fatalf("url.Parse: %v", err)
	}
	res := &fakeResolver{answers: [][]net.IPAddr{
		{{IP: net.ParseIP("93.184.216.34")}},
		{{IP: net.ParseIP("127.0.0.1")}},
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
	assertFirstPinUsed(t, svc, res, srvURL.Port(), &mu, &dialedAddrs)
	assertAgentRedirectBlocked(t, svc, srvURL.Port())
}

func assertFirstPinUsed(t *testing.T, svc *Service, res *fakeResolver, port string, mu *sync.Mutex, dialed *[]string) {
	t.Helper()
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConn1, Caller: CallerAgent, InlineRequest: &Request{
			Schema: 1, Name: "pin", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "http://pin.example:" + port + "/ok"},
		},
	}, func(ExchangeEvent) error { return nil })
	if err != nil {
		t.Fatalf("pinned send failed: %v", err)
	}
	res.mu.Lock()
	calls := res.calls
	res.mu.Unlock()
	if calls != 1 {
		t.Fatalf("resolver calls = %d, want 1", calls)
	}
	mu.Lock()
	firstDial := (*dialed)[0]
	mu.Unlock()
	if !strings.HasPrefix(firstDial, "93.184.216.34:") {
		t.Fatalf("dialed %q, want pinned 93.184.216.34", firstDial)
	}
}

func assertAgentRedirectBlocked(t *testing.T, svc *Service, port string) {
	t.Helper()
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConn1, Caller: CallerAgent, InlineRequest: &Request{
			Schema: 1, Name: "agent-redir", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "http://pin.example:" + port + "/to-loop"},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientEgressBlocked {
		t.Fatalf("agent redirect to loopback = %v, want apiclient.egress_blocked", err)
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
	var gotHeaderA, seenCustom string
	dest := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotHeaderA = r.Header.Get("X-Api-Key")
		seenCustom = r.Header.Get("X-Custom-Sec")
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(dest.Close)
	src := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, dest.URL, http.StatusFound)
	}))
	t.Cleanup(src.Close)

	secrets := &countingSecretPort{values: map[string]string{"kref": "apikey-secret-999", "sref": "custom-secret-888"}}
	bindings := newFakeBindingStore()
	approveDevBinding(t, bindings, "api_key", "kref")
	approveDevBinding(t, bindings, "csec", "sref")
	svc, _ := newTransportTestService(t, &Options{Secrets: secrets, SecretBindings: bindings})
	seedEnv(t, svc, &Environment{
		Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev,
		Variables: []EnvVariable{
			{Name: "api_key", Secret: true, SecretRef: "kref", SecretScope: testScopeWorkspace},
			{Name: "csec", Secret: true, SecretRef: "sref", SecretScope: testScopeWorkspace},
		},
	})
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, InlineRequest: &Request{
			Schema: 1, Name: "strip", Protocol: ProtocolHTTP,
			Auth: &Auth{Type: AuthAPIKey, APIKeyIn: "header", APIKeyName: "X-Api-Key", APIKeyValue: "{{api_key}}"}, // #nosec G101 -- template placeholder.
			Target: &HTTPTarget{
				Method: http.MethodGet, URL: src.URL,
				Headers: []KeyValue{{Key: "X-Custom-Sec", Value: "{{csec}}"}},
			},
		},
	}, func(ExchangeEvent) error { return nil })
	if err != nil {
		t.Fatalf("cross-origin strip send: %v", err)
	}
	if gotHeaderA != "" || seenCustom != "" {
		t.Fatalf("cross-origin leaked headers: X-Api-Key=%q X-Custom-Sec=%q", gotHeaderA, seenCustom)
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

	red := NewRedactor([]redact.Secret{redact.NewSecret("sec/val=123456")})
	if strings.Contains(red.Redact("x="+url.QueryEscape("sec/val=123456")), "sec%2Fval") {
		t.Fatalf("redactor failed to mask query-escaped secret")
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
	assertTwoRootSecretBindings(t)
	assertVaultLockAndDisconnectCancel(t, svc)
}

func assertSaveGrantRules(t *testing.T, svc *Service, clk *clock.Fake) {
	t.Helper()
	p := filepath.Join(t.TempDir(), "out.bin")
	g1 := mustRegisterGrant(t, svc, testOwnerConnA, p)
	if _, err := svc.grants.spend(g1.Token, "conn-b", testWSID, clk.Now()); errcode.CodeOf(err) != errcode.APIClientSaveGrantInvalid {
		t.Fatalf("foreign owner spend = %v, want apiclient.save_grant_invalid", err)
	}
	g2 := mustRegisterGrant(t, svc, testOwnerConnA, p)
	if _, err := svc.grants.spend(g2.Token, testOwnerConnA, testWSID, clk.Now()); err != nil {
		t.Fatalf("valid spend: %v", err)
	}
	if _, err := svc.grants.spend(g2.Token, testOwnerConnA, testWSID, clk.Now()); errcode.CodeOf(err) != errcode.APIClientSaveGrantInvalid {
		t.Fatalf("reused grant = %v, want apiclient.save_grant_invalid", err)
	}
	g3 := mustRegisterGrant(t, svc, testOwnerConnA, p)
	clk.Advance(SaveGrantTTL + time.Second)
	if _, err := svc.grants.spend(g3.Token, testOwnerConnA, testWSID, clk.Now()); errcode.CodeOf(err) != errcode.APIClientSaveGrantInvalid {
		t.Fatalf("expired grant = %v, want apiclient.save_grant_invalid", err)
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
	err := CheckSecretBindings(t.Context(), testWSID, "root-b", testEnvDev, env, disp, bindings)
	var sbErr *SecretBindingError
	if errcode.CodeOf(err) != errcode.APIClientSecretBindingUnapproved || !errors.As(err, &sbErr) || len(sbErr.Bindings) != 1 || sbErr.Bindings[0].Root != "root-b" {
		t.Fatalf("root-b check = %v (%T), want SecretBindingError for root-b", err, err)
	}
}

func assertVaultLockAndDisconnectCancel(t *testing.T, svc *Service) {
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
	var done atomic.Bool
	errCh := make(chan error, 1)
	task := supervise.Go(t.Context(), "test-vault-lock-cancel", func(tctx context.Context) error {
		errCh <- svc.Send(tctx, &SendInput{
			WorkspaceID: testWSID, Owner: testOwnerConn1, InlineRequest: &Request{
				Schema: 1, Name: "hang", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: hangSrv.URL},
			},
		}, func(ExchangeEvent) error { return nil })
		done.Store(true)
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
}
