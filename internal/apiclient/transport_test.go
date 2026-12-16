package apiclient

import (
	"context"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

type fakeResolver struct {
	mu      sync.Mutex
	calls   int
	answers [][]net.IPAddr
	err     error
}

func (r *fakeResolver) LookupIPAddr(_ context.Context, _ string) ([]net.IPAddr, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.err != nil {
		return nil, r.err
	}
	idx := r.calls
	if idx >= len(r.answers) {
		idx = len(r.answers) - 1
	}
	r.calls++
	return r.answers[idx], nil
}

type fakeBindingStore struct {
	mu       sync.Mutex
	bindings map[string]SecretBinding
}

func newFakeBindingStore() *fakeBindingStore {
	return &fakeBindingStore{bindings: make(map[string]SecretBinding)}
}

func bindingKey(ws, root, env, varName string) string {
	return ws + "\x00" + root + "\x00" + env + "\x00" + varName
}

func (s *fakeBindingStore) ListSecretBindings(_ context.Context, ws, root, env string) ([]SecretBinding, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var out []SecretBinding
	for _, b := range s.bindings {
		if b.WorkspaceID == ws && (root == "" || b.RootName == root) && (env == "" || b.EnvironmentName == env) {
			out = append(out, b)
		}
	}
	return out, nil
}

func (s *fakeBindingStore) ApproveSecretBinding(_ context.Context, b *SecretBinding) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.bindings[bindingKey(b.WorkspaceID, b.RootName, b.EnvironmentName, b.VariableName)] = *b
	return nil
}

func (s *fakeBindingStore) IsSecretBindingApproved(_ context.Context, ws, root, env, varName, ref, scope string) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	b, ok := s.bindings[bindingKey(ws, root, env, varName)]
	return ok && b.SecretRef == ref && b.SecretScope == scope, nil
}

type countingSecretPort struct {
	calls  atomic.Int32
	values map[string]string
	locked bool
}

func (p *countingSecretPort) OpenSecret(_ context.Context, _, _, ref string) (redact.Secret, error) {
	p.calls.Add(1)
	if p.locked {
		return redact.Secret{}, errcode.New(errcode.APIClientVaultLocked, "vault is locked")
	}
	val, ok := p.values[ref]
	if !ok {
		return redact.Secret{}, errcode.New(errcode.APIClientSecretNotFound, "not found")
	}
	return redact.NewSecret(val), nil
}

type fakeWSFiles struct {
	root string
}

func (f fakeWSFiles) OpenWorkspaceFile(_ context.Context, _, _, relPath string, maxBytes int64) (io.ReadCloser, int64, error) {
	clean := filepath.Clean(relPath)
	if filepath.IsAbs(clean) || strings.HasPrefix(clean, "..") {
		return nil, 0, errcode.New(errcode.WorkspacePathOutsideRoot, "outside workspace")
	}
	full := filepath.Join(f.root, clean)
	resolved, err := filepath.EvalSymlinks(full)
	if err != nil {
		return nil, 0, errcode.New(errcode.WorkspaceFileNotFound, "file not found")
	}
	rootResolved, rerr := filepath.EvalSymlinks(f.root)
	if rerr != nil || !withinDir(rootResolved, resolved) {
		return nil, 0, errcode.New(errcode.WorkspacePathOutsideRoot, "symlink escapes workspace")
	}
	info, err := os.Stat(resolved)
	if err != nil || !info.Mode().IsRegular() {
		return nil, 0, errcode.New(errcode.WorkspaceFileNotFound, "not regular")
	}
	if maxBytes > 0 && info.Size() > maxBytes {
		return nil, 0, errcode.New(errcode.WorkspaceFileTooLarge, "too large")
	}
	fh, err := os.Open(resolved) // #nosec G304 -- resolved and confined to f.root above.
	if err != nil {
		return nil, 0, errcode.New(errcode.WorkspaceFileNotFound, "open failed")
	}
	return fh, info.Size(), nil
}

type testActiveEnvStore struct {
	mu    sync.Mutex
	store map[string]string
}

func (m *testActiveEnvStore) GetActiveEnvironment(_ context.Context, ws string) (string, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.store[ws], nil
}

func (m *testActiveEnvStore) SetActiveEnvironment(_ context.Context, ws, env string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.store[ws] = env
	return nil
}

func (m *testActiveEnvStore) ClearActiveEnvironmentIf(_ context.Context, ws, expected string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.store[ws] == expected {
		delete(m.store, ws)
	}
	return nil
}

func newTransportTestService(t *testing.T, opts *Options) (*Service, *testutil.SyncBuffer) {
	t.Helper()
	var logBuf testutil.SyncBuffer
	if opts.Files == nil {
		opts.Files = newMemFiles()
	}
	if opts.Clock == nil {
		opts.Clock = clock.NewFake(time.Date(2026, 12, 16, 0, 0, 0, 0, time.UTC))
	}
	if opts.Random == nil {
		opts.Random = ids.CryptoRandom{}
	}
	if opts.IDs == nil {
		opts.IDs = ids.NewUUIDv7(opts.Clock, opts.Random)
	}
	opts.Logger = slog.New(slog.NewTextHandler(&logBuf, nil))
	svc, err := New(opts)
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	return svc, &logBuf
}

func seedEnv(t *testing.T, svc *Service, env *Environment) {
	t.Helper()
	if _, err := svc.SaveEnvironment(t.Context(), testWSID, testRootMain, env.Name, "", env); err != nil {
		t.Fatalf("SaveEnvironment(%s): %v", env.Name, err)
	}
}

func approveDevBinding(t *testing.T, store *fakeBindingStore, varName, ref string) {
	t.Helper()
	if err := store.ApproveSecretBinding(t.Context(), &SecretBinding{
		WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, VariableName: varName, SecretRef: ref, SecretScope: testScopeWorkspace,
	}); err != nil {
		t.Fatalf("ApproveSecretBinding(%s): %v", varName, err)
	}
}

func TestAPIE06HTTPSendAndEventStream(t *testing.T) {
	t.Parallel()
	var mu sync.Mutex
	var gotMethod, gotQuery, gotAuth, gotBody, gotCT string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		b, rerr := io.ReadAll(r.Body)
		if rerr != nil {
			http.Error(w, "read error", http.StatusInternalServerError)
			return
		}
		mu.Lock()
		gotMethod, gotQuery, gotAuth, gotCT, gotBody = r.Method, r.URL.RawQuery, r.Header.Get("Authorization"), r.Header.Get("Content-Type"), string(b)
		authCopy := gotAuth
		mu.Unlock()
		w.Header().Set("X-Echo", authCopy)
		w.Header().Set("Set-Cookie", "sid=abc; Path=/")
		w.WriteHeader(http.StatusOK)
		if _, werr := io.WriteString(w, "resp-"+authCopy); werr != nil {
			return
		}
	}))
	t.Cleanup(srv.Close)

	wsDir := setupWSBodyFixture(t)
	const (
		refTok    = "tok"
		secretVal = "super-secret-value-999"
	)
	secrets := &countingSecretPort{values: map[string]string{refTok: secretVal}}
	bindings := newFakeBindingStore()
	approveDevBinding(t, bindings, "api_tok", refTok)
	svc, logBuf := newTransportTestService(t, &Options{
		Secrets: secrets, SecretBindings: bindings, WorkspaceFiles: fakeWSFiles{root: wsDir},
	})
	seedEnv(t, svc, &Environment{
		Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev,
		Variables: []EnvVariable{{Name: "api_tok", Secret: true, SecretRef: refTok, SecretScope: testScopeWorkspace}},
	})

	assertJSONSendAndEvents(t, svc, srv.URL, secretVal, logBuf)
	mu.Lock()
	if gotMethod != http.MethodPost || !strings.Contains(gotQuery, "q=1") || gotAuth != "Bearer "+secretVal || gotBody != `{"hello":"world"}` {
		mu.Unlock()
		t.Fatalf("unexpected request: method=%q query=%q auth=%q body=%q", gotMethod, gotQuery, gotAuth, gotBody)
	}
	mu.Unlock()

	assertHostManagedHeadersRefused(t, svc, srv.URL)
	assertAllBodyKinds(t, svc, srv.URL, func() (string, string) {
		mu.Lock()
		defer mu.Unlock()
		return gotBody, gotCT
	})
	assertSymlinkBodyRefused(t, svc, srv.URL)
}

func setupWSBodyFixture(t *testing.T) string {
	t.Helper()
	wsDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(wsDir, testPayloadFile), []byte("file-bytes-123"), 0o600); err != nil {
		t.Fatalf("write payload: %v", err)
	}
	outside := filepath.Join(t.TempDir(), "secret.txt")
	if err := os.WriteFile(outside, []byte("nope"), 0o600); err != nil {
		t.Fatalf("write outside: %v", err)
	}
	if err := os.Symlink(outside, filepath.Join(wsDir, "escape.bin")); err != nil {
		t.Fatalf("symlink: %v", err)
	}
	return wsDir
}

func assertJSONSendAndEvents(t *testing.T, svc *Service, srvURL, secretVal string, logBuf *testutil.SyncBuffer) {
	t.Helper()
	var events []ExchangeEvent
	req := &Request{
		Schema: 1, Name: "post-json", Protocol: ProtocolHTTP,
		Auth: &Auth{Type: AuthBearer, Token: "{{api_tok}}"}, // #nosec G101 -- template placeholder, not a credential.
		Target: &HTTPTarget{
			Method:  http.MethodPost,
			URL:     srvURL + "/items?tok={{api_tok}}",
			Query:   []KeyValue{{Key: "q", Value: "1"}},
			Headers: []KeyValue{{Key: "X-Custom", Value: "ok"}},
			Body:    &Body{Kind: BodyJSON, Text: `{"hello":"world"}`},
		},
	}
	if err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, RootName: testRootMain, InlineRequest: req, EnvironmentName: testEnvDev,
	}, func(ev ExchangeEvent) error {
		events = append(events, ev)
		return nil
	}); err != nil {
		t.Fatalf("Send json: %v", err)
	}
	kinds := make([]ExchangeEventKind, 0, len(events))
	var recvBody strings.Builder
	for _, ev := range events {
		kinds = append(kinds, ev.Kind)
		assertEventDoesNotLeakSecret(t, &ev, secretVal)
		if ev.Received != nil && len(ev.Received.Chunk) > 0 {
			recvBody.Write(ev.Received.Chunk)
		}
	}
	wantPrefix := []ExchangeEventKind{EventStarted, EventConnected, EventSent, EventReceived}
	if len(kinds) < 5 || !slices.Equal(kinds[:4], wantPrefix) || kinds[len(kinds)-1] != EventClosed {
		t.Fatalf("event order = %v, want %v ... closed", kinds, wantPrefix)
	}
	if strings.Contains(recvBody.String(), secretVal) {
		t.Fatalf("response body leaked echoed secret: %q", recvBody.String())
	}
	if strings.Contains(logBuf.String(), secretVal) || strings.Contains(logBuf.String(), srvURL) {
		t.Fatalf("logs leaked secret or URL: %s", logBuf.String())
	}
}

func assertEventDoesNotLeakSecret(t *testing.T, ev *ExchangeEvent, secretVal string) {
	t.Helper()
	if ev.Started != nil && strings.Contains(ev.Started.DisplayURL, secretVal) {
		t.Fatalf("started event leaked secret URL: %q", ev.Started.DisplayURL)
	}
	if ev.Sent == nil {
		return
	}
	for _, h := range ev.Sent.Headers {
		if strings.EqualFold(h.Key, "Authorization") && strings.Contains(h.Value, secretVal) {
			t.Fatalf("sent header leaked Authorization: %q", h.Value)
		}
	}
}

func assertHostManagedHeadersRefused(t *testing.T, svc *Service, srvURL string) {
	t.Helper()
	for _, bad := range []string{"Host", "Content-Length", "Transfer-Encoding", "Connection"} {
		err := svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, InlineRequest: &Request{
				Schema: 1, Name: "bad-hdr", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: srvURL, Headers: []KeyValue{{Key: bad, Value: "x"}}},
			},
		}, func(ExchangeEvent) error { return nil })
		if errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("host-managed header %s: got %v, want apiclient.invalid", bad, err)
		}
	}
}

func assertAllBodyKinds(t *testing.T, svc *Service, srvURL string, readLast func() (string, string)) {
	t.Helper()
	cases := []struct {
		name string
		body *Body
		want string
	}{
		{"none", &Body{Kind: BodyNone}, ""},
		{"text", &Body{Kind: BodyText, Text: "plain"}, "plain"},
		{"xml", &Body{Kind: BodyXML, Text: "<a/>"}, "<a/>"},
		{"form", &Body{Kind: BodyFormURLEncoded, Form: []KeyValue{{Key: "k", Value: "v"}}}, "k=v"},
		{"file", &Body{Kind: BodyFile, FilePath: testPayloadFile}, "file-bytes-123"},
		{"multipart", &Body{Kind: BodyMultipart, Multipart: []MultipartPart{
			{Name: "field", Value: "val"},
			{Name: "upload", FilePath: testPayloadFile},
		}}, "file-bytes-123"},
	}
	for _, tc := range cases {
		err := svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, InlineRequest: &Request{
				Schema: 1, Name: tc.name, Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodPost, URL: srvURL, Body: tc.body},
			},
		}, func(ExchangeEvent) error { return nil })
		if err != nil {
			t.Fatalf("Send %s: %v", tc.name, err)
		}
		gotBody, gotCT := readLast()
		if tc.want != "" && !strings.Contains(gotBody, tc.want) {
			t.Fatalf("%s body = %q, want substring %q (ct=%q)", tc.name, gotBody, tc.want, gotCT)
		}
	}
}

func assertSymlinkBodyRefused(t *testing.T, svc *Service, srvURL string) {
	t.Helper()
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, InlineRequest: &Request{
			Schema: 1, Name: "escape", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodPost, URL: srvURL, Body: &Body{Kind: BodyFile, FilePath: "escape.bin"}},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.WorkspacePathOutsideRoot {
		t.Fatalf("symlink escape body = %v, want path_outside_root", err)
	}
}

func TestAPIE06CancelStopsImmediatelyAndFreesConnection(t *testing.T) {
	t.Parallel()
	entered := make(chan struct{})
	release := make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) {
		close(entered)
		select {
		case <-release:
		case <-r.Context().Done():
		}
	}))
	t.Cleanup(func() { close(release); srv.Close() })

	svc, _ := newTransportTestService(t, &Options{})
	exIDCh := make(chan string, 1)
	done := make(chan error, 1)
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	task := supervise.Go(ctx, "test-send-cancel", func(tctx context.Context) error {
		done <- svc.Send(tctx, &SendInput{
			WorkspaceID: testWSID, InlineRequest: &Request{
				Schema: 1, Name: "hang", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL},
			},
		}, func(ev ExchangeEvent) error {
			if ev.Kind == EventStarted {
				exIDCh <- ev.ExchangeID
			}
			return nil
		})
		return nil
	})
	testutil.Await(t, entered)
	exID := testutil.Await(t, exIDCh)
	if !svc.Cancel(exID) {
		t.Fatalf("Cancel(%q) = false, want true", exID)
	}
	err := testutil.Await(t, done)
	if werr := task.Wait(); werr != nil {
		t.Fatalf("supervised send task: %v", werr)
	}
	if errcode.CodeOf(err) != errcode.APIClientCanceled {
		t.Fatalf("canceled send err = %v, want apiclient.canceled", err)
	}
	svc.sendMu.Lock()
	inflight := svc.wsInflight[testWSID]
	svc.sendMu.Unlock()
	if inflight != 0 {
		t.Fatalf("wsInflight after cancel = %d, want 0", inflight)
	}
}

func TestAPIE06CookiesScopedAndCleared(t *testing.T) {
	t.Parallel()
	var (
		mu         sync.Mutex
		seenCookie string
	)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		seenCookie = r.Header.Get("Cookie")
		mu.Unlock()
		http.SetCookie(w, &http.Cookie{Name: "session", Value: "v1", Path: "/", HttpOnly: true, Secure: true, SameSite: http.SameSiteLaxMode})
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(srv.Close)

	active := &testActiveEnvStore{store: map[string]string{testWSID: testEnvDev}}
	svc, _ := newTransportTestService(t, &Options{ActiveEnv: active})
	seedEnv(t, svc, &Environment{Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev})
	seedEnv(t, svc, &Environment{Schema: 1, Name: testEnvStg, EnvLabel: testEnvStg})

	send := func(env string) string {
		t.Helper()
		err := svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, EnvironmentName: env, InlineRequest: &Request{
				Schema: 1, Name: "ck", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL},
			},
		}, func(ExchangeEvent) error { return nil })
		if err != nil {
			t.Fatalf("Send(%s): %v", env, err)
		}
		mu.Lock()
		defer mu.Unlock()
		return seenCookie
	}
	send(testEnvDev)
	if got := send(testEnvDev); !strings.Contains(got, "session=v1") {
		t.Fatalf("dev second send cookie = %q, want session=v1", got)
	}
	if got := send(testEnvStg); got != "" {
		t.Fatalf("stg must not see dev cookie, got %q", got)
	}
	svc.ClearCookies(testWSID, testEnvDev)
	if got := send(testEnvDev); got != "" {
		t.Fatalf("after ClearCookies dev cookie = %q, want empty", got)
	}
	send(testEnvDev)
	svc.OnVaultLock()
	if got := send(testEnvDev); got != "" {
		t.Fatalf("after OnVaultLock dev cookie = %q, want empty", got)
	}
}

func TestAPIE07CRLFAndNULRefusedAfterSubstitution(t *testing.T) {
	t.Parallel()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(srv.Close)

	const refBad = "bad_sec"
	for _, bad := range []string{"a\rb", "a\nb", "a\x00b"} {
		secrets := &countingSecretPort{values: map[string]string{refBad: bad}}
		bindings := newFakeBindingStore()
		approveDevBinding(t, bindings, "inj", refBad)
		svc, _ := newTransportTestService(t, &Options{Secrets: secrets, SecretBindings: bindings})
		seedEnv(t, svc, &Environment{
			Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev,
			Variables: []EnvVariable{{Name: "inj", Secret: true, SecretRef: refBad, SecretScope: testScopeWorkspace}},
		})
		err := svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, InlineRequest: &Request{
				Schema: 1, Name: "crlf-url", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL + "/{{inj}}"},
			},
		}, func(ExchangeEvent) error { return nil })
		if errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("URL injection %q: got %v, want apiclient.invalid", bad, err)
		}
		err = svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, InlineRequest: &Request{
				Schema: 1, Name: "crlf-hdr", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL, Headers: []KeyValue{{Key: "X-T", Value: "{{inj}}"}}},
			},
		}, func(ExchangeEvent) error { return nil })
		if errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("header value injection %q: got %v, want apiclient.invalid", bad, err)
		}
	}
}

func TestAPIE08RedirectsAndDNSRebinding(t *testing.T) {
	t.Parallel()
	assertEgressAddressClasses(t)
	assertDNSRebindingPinned(t)
	assertCrossOriginAndLoopRedirects(t)
	assertHTTPSDowngradeWarning(t)
}

func assertEgressAddressClasses(t *testing.T) {
	t.Helper()
	denied := []string{
		"127.0.0.1", "::1", "::ffff:127.0.0.1",
		"169.254.169.254", "::ffff:169.254.169.254", "fd00:ec2::254",
		"169.254.1.1", "fe80::1",
		"10.0.0.1", "172.16.0.1", "192.168.1.1", "fc00::1",
	}
	for _, s := range denied {
		ip := netip.MustParseAddr(s)
		if dec := CheckEgressAddress(CallerAgent, ip); dec.Allowed {
			t.Fatalf("agent must deny %s (class=%s)", s, dec.Class)
		}
		if dec := CheckEgressAddress(CallerUser, ip); !dec.Allowed {
			t.Fatalf("user must allow %s", s)
		}
	}
	if dec := CheckEgressAddress(CallerAgent, netip.MustParseAddr("93.184.216.34")); !dec.Allowed {
		t.Fatalf("agent must allow public IP")
	}
}

func assertDNSRebindingPinned(t *testing.T) {
	t.Helper()
	res := &fakeResolver{answers: [][]net.IPAddr{
		{{IP: net.ParseIP("93.184.216.34")}},
		{{IP: net.ParseIP("127.0.0.1")}},
	}}
	eg := NewEgress(res)
	pin, err := eg.ResolveAndPin(t.Context(), CallerAgent, "rebind.example", "443")
	if err != nil {
		t.Fatalf("first resolve: %v", err)
	}
	if pin.IP.String() != "93.184.216.34" {
		t.Fatalf("pinned IP = %s, want 93.184.216.34", pin.IP)
	}
	if _, rerr := eg.ResolveAndPin(t.Context(), CallerAgent, "rebind.example", "443"); errcode.CodeOf(rerr) != errcode.APIClientEgressBlocked {
		t.Fatalf("second resolve (rebind) = %v, want apiclient.egress_blocked", rerr)
	}
}

func assertCrossOriginAndLoopRedirects(t *testing.T) {
	t.Helper()
	var (
		mu                   sync.Mutex
		lastAuth, lastCookie string
	)
	targetSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		lastAuth = r.Header.Get("Authorization")
		lastCookie = r.Header.Get("Cookie")
		mu.Unlock()
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(targetSrv.Close)
	redirSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/cross":
			http.Redirect(w, r, targetSrv.URL, http.StatusFound)
		case "/loop":
			http.Redirect(w, r, "/loop", http.StatusFound)
		}
	}))
	t.Cleanup(redirSrv.Close)

	svc := newCrossOriginTestService(t)
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, InlineRequest: &Request{
			Schema: 1, Name: "cross", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{
				Method: http.MethodGet, URL: redirSrv.URL + "/cross",
				Headers: []KeyValue{
					{Key: "Authorization", Value: "Bearer {{auth_tok}}"},
					{Key: "Cookie", Value: "{{ck_val}}"},
				},
			},
		},
	}, func(ExchangeEvent) error { return nil })
	if err != nil {
		t.Fatalf("cross-origin redirect: %v", err)
	}
	mu.Lock()
	gotAuth, gotCookie := lastAuth, lastCookie
	mu.Unlock()
	if gotAuth != "" || gotCookie != "" {
		t.Fatalf("cross-origin redirect must drop auth/cookie, got auth=%q cookie=%q", gotAuth, gotCookie)
	}
	assertRedirectLoopLimit(t, svc, redirSrv.URL+"/loop")
}

func newCrossOriginTestService(t *testing.T) *Service {
	t.Helper()
	const (
		refAuth = "auth_ref"
		refCK   = "ck_ref"
	)
	secrets := &countingSecretPort{values: map[string]string{refAuth: "redir-secret-token", refCK: "c=1"}}
	bindings := newFakeBindingStore()
	approveDevBinding(t, bindings, "auth_tok", refAuth)
	approveDevBinding(t, bindings, "ck_val", refCK)
	svc, _ := newTransportTestService(t, &Options{Secrets: secrets, SecretBindings: bindings})
	seedEnv(t, svc, &Environment{
		Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev,
		Variables: []EnvVariable{
			{Name: "auth_tok", Secret: true, SecretRef: refAuth, SecretScope: testScopeWorkspace},
			{Name: "ck_val", Secret: true, SecretRef: refCK, SecretScope: testScopeWorkspace},
		},
	})
	return svc
}

func assertRedirectLoopLimit(t *testing.T, svc *Service, loopURL string) {
	t.Helper()
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, InlineRequest: &Request{
			Schema: 1, Name: "loop", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: loopURL},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientTooManyRedirects {
		t.Fatalf("redirect loop = %v, want apiclient.too_many_redirects", err)
	}
}

func assertHTTPSDowngradeWarning(t *testing.T) {
	t.Helper()
	plain := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(plain.Close)
	tlsSrv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, plain.URL, http.StatusFound)
	}))
	t.Cleanup(tlsSrv.Close)
	svc, _ := newTransportTestService(t, &Options{})
	noVerify := false
	req := &Request{
		Schema: 1, Name: "downgrade", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: tlsSrv.URL, Settings: &HTTPSettings{VerifyTLS: &noVerify}},
	}
	warnTok := fetchWarningToken(t, svc, &SendInput{WorkspaceID: testWSID, Owner: testOwnerConn1, InlineRequest: req})
	var sawWarning bool
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConn1, WarningConfirmationToken: warnTok, InlineRequest: req,
	}, func(ev ExchangeEvent) error {
		if ev.Kind == EventWarning && ev.Warning != nil && ev.Warning.Code == "https_downgrade" {
			sawWarning = true
		}
		return nil
	})
	if err != nil || !sawWarning {
		t.Fatalf("user HTTPS->HTTP downgrade = (err=%v, sawWarning=%v), want warning", err, sawWarning)
	}
	u1, e1 := url.Parse("https://example.com")
	u2, e2 := url.Parse("http://example.com")
	if e1 != nil || e2 != nil || sameOrigin(u1, u2) {
		t.Fatalf("https and http must not be sameOrigin (e1=%v, e2=%v)", e1, e2)
	}
}
