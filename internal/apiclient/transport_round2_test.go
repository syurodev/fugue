package apiclient

import (
	"bufio"
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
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
)

func TestAPIE08MetadataRedirectBlocked(t *testing.T) {
	t.Parallel()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/to-meta" {
			http.Redirect(w, r, "http://169.254.169.254/latest/api/token", http.StatusTemporaryRedirect)
			return
		}
		w.WriteHeader(http.StatusOK)
		if _, err := io.WriteString(w, "meta-ok"); err != nil {
			return
		}
	}))
	t.Cleanup(srv.Close)
	srvURL, err := url.Parse(srv.URL)
	if err != nil {
		t.Fatalf("url.Parse: %v", err)
	}
	res := &hostResolver{hosts: map[string][]net.IPAddr{
		testHostPub: {{IP: net.ParseIP("93.184.216.34")}},
	}}
	svc, _ := newTransportTestService(t, &Options{Resolver: res})
	var mu sync.Mutex
	var dialed []string
	baseDialer := &net.Dialer{}
	mustHTTPTransport(t, svc).dialFn = func(ctx context.Context, network, addr string) (net.Conn, error) {
		mu.Lock()
		dialed = append(dialed, addr)
		mu.Unlock()
		return baseDialer.DialContext(ctx, network, srvURL.Host)
	}

	err = svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConn1, InlineRequest: &Request{
			Schema: 1, Name: "redir-meta", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "http://pub.example:" + srvURL.Port() + "/to-meta"},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientEgressBlocked {
		t.Fatalf("redirect to metadata = %v, want apiclient.egress_blocked", err)
	}
	mu.Lock()
	for _, addr := range dialed {
		if strings.HasPrefix(addr, "169.254.169.254:") {
			mu.Unlock()
			t.Fatalf("metadata address %s was dialed after redirect", addr)
		}
	}
	mu.Unlock()

	metaReq := &Request{
		Schema: 1, Name: "direct-meta", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: "http://169.254.169.254:" + srvURL.Port() + "/ok"},
	}
	tok := fetchWarningToken(t, svc, &SendInput{WorkspaceID: testWSID, Owner: testOwnerConn1, InlineRequest: metaReq})
	if err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConn1, WarningConfirmationToken: tok, InlineRequest: metaReq,
	}, func(ExchangeEvent) error { return nil }); err != nil {
		t.Fatalf("confirmed direct metadata send failed: %v", err)
	}
}

func startBasicAuthEchoServer(t *testing.T) *httptest.Server {
	t.Helper()
	var (
		mu       sync.Mutex
		redirURL string
	)
	echoSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		auth := r.Header.Get("Authorization")
		if r.URL.Path == "/start" {
			mu.Lock()
			target := redirURL
			mu.Unlock()
			w.Header().Set("X-Echo-Auth", auth)
			w.Header().Set("Location", target+"/done?a="+url.QueryEscape(auth))
			w.WriteHeader(http.StatusFound)
			return
		}
		payload, err := json.Marshal(map[string]string{"auth": auth, "slash": auth + "/tail"})
		if err != nil {
			http.Error(w, "marshal", http.StatusInternalServerError)
			return
		}
		w.Header().Set("X-Echo-Auth", auth)
		w.WriteHeader(http.StatusOK)
		if _, werr := w.Write(bytes.ReplaceAll(payload, []byte("/"), []byte(`\/`))); werr != nil {
			return
		}
	}))
	t.Cleanup(echoSrv.Close)
	mu.Lock()
	redirURL = echoSrv.URL
	mu.Unlock()
	return echoSrv
}

func TestAPIE05BasicAuthRedactorAndEcho(t *testing.T) {
	t.Parallel()
	const (
		userVal = "alice"
		passRef = "basic_pw"
		passVal = "my/secret&pass=123"
	)
	echoSrv := startBasicAuthEchoServer(t)
	secrets := &countingSecretPort{values: map[string]string{passRef: passVal}}
	bindings := newFakeBindingStore()
	approveDevBinding(t, bindings, "pw", passRef)
	svc, _ := newTransportTestService(t, &Options{Secrets: secrets, SecretBindings: bindings})
	seedEnv(t, svc, &Environment{
		Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev,
		Variables: []EnvVariable{{Name: "pw", Secret: true, SecretRef: passRef, SecretScope: testScopeWorkspace}},
	})

	var events []ExchangeEvent
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, InlineRequest: &Request{
			Schema: 1, Name: "basic-echo", Protocol: ProtocolHTTP,
			Auth:   &Auth{Type: AuthBasic, Username: userVal, Password: "{{pw}}"},
			Target: &HTTPTarget{Method: http.MethodGet, URL: echoSrv.URL + "/start"},
		},
	}, func(ev ExchangeEvent) error {
		events = append(events, ev)
		return nil
	})
	if err != nil {
		t.Fatalf("Send basic-echo: %v", err)
	}
	assertEventsCleanOfBasicCreds(t, events, userVal, passVal)
}

func assertEventsCleanOfBasicCreds(t *testing.T, events []ExchangeEvent, userVal, passVal string) {
	t.Helper()
	creds := userVal + ":" + passVal
	forbidden := []string{
		passVal,
		creds,
		base64.StdEncoding.EncodeToString([]byte(creds)),
		base64.RawStdEncoding.EncodeToString([]byte(creds)),
		base64.URLEncoding.EncodeToString([]byte(creds)),
		base64.RawURLEncoding.EncodeToString([]byte(creds)),
	}
	rawEvents, jerr := json.Marshal(events)
	if jerr != nil {
		t.Fatalf("marshal events: %v", jerr)
	}
	for _, needle := range forbidden {
		if strings.Contains(string(rawEvents), needle) {
			t.Fatalf("events leaked credential variant %q: %s", needle, string(rawEvents))
		}
	}
}

func TestAPIE08CrossOrigin307SecretBodyRefused(t *testing.T) {
	t.Parallel()
	var destHits atomic.Int32
	dest := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		destHits.Add(1)
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(dest.Close)
	src := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, dest.URL, http.StatusTemporaryRedirect)
	}))
	t.Cleanup(src.Close)

	wsDir := setupWSBodyFixture(t)
	secrets := &countingSecretPort{values: map[string]string{testSecretRefS: "body-secret-999"}}
	bindings := newFakeBindingStore()
	approveDevBinding(t, bindings, "bsec", testSecretRefS)
	svc, _ := newTransportTestService(t, &Options{
		Secrets: secrets, SecretBindings: bindings, WorkspaceFiles: fakeWSFiles{root: wsDir},
	})
	seedEnv(t, svc, &Environment{
		Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev,
		Variables: []EnvVariable{{Name: "bsec", Secret: true, SecretRef: testSecretRefS, SecretScope: testScopeWorkspace}},
	})

	for _, tc := range []struct {
		name string
		body *Body
	}{
		{"json-secret", &Body{Kind: BodyJSON, Text: `{"secret":"{{bsec}}"}`}},
		{"file-body", &Body{Kind: BodyFile, FilePath: testPayloadFile}},
	} {
		err := svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, InlineRequest: &Request{
				Schema: 1, Name: tc.name, Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodPost, URL: src.URL, Body: tc.body},
			},
		}, func(ExchangeEvent) error { return nil })
		if errcode.CodeOf(err) != errcode.APIClientEgressBlocked {
			t.Fatalf("%s cross-origin 307 = %v, want apiclient.egress_blocked", tc.name, err)
		}
	}
	if destHits.Load() != 0 {
		t.Fatalf("destination received %d requests, want 0", destHits.Load())
	}
}

func TestAPIE09SaveGrantTOCTOUAndNoConsumeOnEmpty(t *testing.T) {
	t.Parallel()
	parentDir := t.TempDir()
	racePath := filepath.Join(parentDir, "race.bin")
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/head", "/empty":
			w.WriteHeader(http.StatusOK)
		case "/nocontent":
			w.WriteHeader(http.StatusNoContent)
		case "/race":
			if err := os.WriteFile(racePath, []byte("existing"), 0o600); err != nil {
				http.Error(w, "write", http.StatusInternalServerError)
				return
			}
			w.WriteHeader(http.StatusOK)
			if _, err := io.WriteString(w, "new-data"); err != nil {
				return
			}
		default:
			w.WriteHeader(http.StatusOK)
			if _, err := io.WriteString(w, "real-body"); err != nil {
				return
			}
		}
	}))
	t.Cleanup(srv.Close)

	svc, _ := newTransportTestService(t, &Options{})
	assertSaveGrantSwappedDirRefused(t, svc, srv.URL, parentDir)
	assertSaveGrantRaceNoOverwrite(t, svc, srv.URL, parentDir, racePath)
	assertSaveGrantNotConsumedOnEmpty(t, svc, srv.URL, parentDir)
}

func assertSaveGrantSwappedDirRefused(t *testing.T, svc *Service, srvURL, parentDir string) {
	t.Helper()
	subDir := filepath.Join(parentDir, "sub")
	otherDir := filepath.Join(parentDir, "other")
	if err := os.MkdirAll(subDir, 0o700); err != nil {
		t.Fatalf("mkdir sub: %v", err)
	}
	if err := os.MkdirAll(otherDir, 0o700); err != nil {
		t.Fatalf("mkdir other: %v", err)
	}
	swapGrant := mustRegisterGrant(t, svc, filepath.Join(subDir, "out.bin"))
	if err := os.RemoveAll(subDir); err != nil {
		t.Fatalf("remove sub: %v", err)
	}
	if err := os.Symlink(otherDir, subDir); err != nil {
		t.Fatalf("symlink sub: %v", err)
	}
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConnA, SaveGrantToken: swapGrant.Token, InlineRequest: &Request{
			Schema: 1, Name: "swap", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: srvURL + "/ok"},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientSaveGrantInvalid {
		t.Fatalf("swapped dir grant = %v, want apiclient.save_grant_invalid", err)
	}
}

func assertSaveGrantRaceNoOverwrite(t *testing.T, svc *Service, srvURL, parentDir, racePath string) {
	t.Helper()
	raceGrant := mustRegisterGrant(t, svc, racePath)
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConnA, SaveGrantToken: raceGrant.Token, InlineRequest: &Request{
			Schema: 1, Name: "race", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: srvURL + "/race"},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientSavePathInvalid {
		t.Fatalf("race create overwrite=false = %v, want apiclient.save_path_invalid", err)
	}
	assertSavedFileMatches(t, parentDir, "race.bin", "existing")
}

func sendWithSaveGrantCaptureClose(t *testing.T, svc *Service, tok, method, targetURL string) (*ClosedEvent, error) {
	t.Helper()
	var closed *ClosedEvent
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Owner: testOwnerConnA, SaveGrantToken: tok, InlineRequest: &Request{
			Schema: 1, Name: "save-grant-check", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: method, URL: targetURL},
		},
	}, func(ev ExchangeEvent) error {
		if ev.Closed != nil {
			closed = ev.Closed
		}
		return nil
	})
	return closed, err
}

func assertSaveGrantNotConsumedOnEmpty(t *testing.T, svc *Service, srvURL, parentDir string) {
	t.Helper()
	emptyPath := filepath.Join(parentDir, "empty.bin")
	reuseGrant := mustRegisterGrant(t, svc, emptyPath)
	for _, tc := range []struct {
		method string
		path   string
	}{
		{http.MethodHead, "/head"},
		{http.MethodGet, "/nocontent"},
		{http.MethodGet, "/empty"},
	} {
		closed, err := sendWithSaveGrantCaptureClose(t, svc, reuseGrant.Token, tc.method, srvURL+tc.path)
		if err != nil || closed == nil || closed.SavedToFile || closed.SavedPath != "" {
			t.Fatalf("%s %s closed=(%+v, err=%v), want SavedToFile=false SavedPath=\"\"", tc.method, tc.path, closed, err)
		}
		if _, statErr := os.Stat(emptyPath); !os.IsNotExist(statErr) {
			t.Fatalf("%s %s unexpectedly created file: %v", tc.method, tc.path, statErr)
		}
	}
	closed, err := sendWithSaveGrantCaptureClose(t, svc, reuseGrant.Token, http.MethodGet, srvURL+"/ok")
	if err != nil || closed == nil || !closed.SavedToFile || closed.SavedPath != emptyPath {
		t.Fatalf("subsequent non-empty Send = (%+v, err=%v), want SavedToFile=true SavedPath=%q", closed, err, emptyPath)
	}
	assertSavedFileMatches(t, parentDir, "empty.bin", "real-body")
}

func TestAPIE09DeflateZlibAndRawThroughSend(t *testing.T) {
	t.Parallel()
	plain := []byte("hello-deflate-world-12345")
	zlibBody := compressPayload(t, encDeflate, plain)
	rawBody := compressPayload(t, "raw-deflate", plain)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Encoding", encDeflate)
		w.WriteHeader(http.StatusOK)
		if r.URL.Path == "/zlib" {
			if _, err := w.Write(zlibBody); err != nil {
				return
			}
			return
		}
		if _, err := w.Write(rawBody); err != nil {
			return
		}
	}))
	t.Cleanup(srv.Close)

	svc, _ := newTransportTestService(t, &Options{})
	for _, p := range []string{"/zlib", "/raw"} {
		var got bytes.Buffer
		err := svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, InlineRequest: &Request{
				Schema: 1, Name: "deflate", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL + p},
			},
		}, func(ev ExchangeEvent) error {
			if ev.Received != nil && len(ev.Received.Chunk) > 0 {
				got.Write(ev.Received.Chunk)
			}
			return nil
		})
		if err != nil || !bytes.Equal(got.Bytes(), plain) {
			t.Fatalf("%s deflate = (%q, %v), want %q", p, got.String(), err, plain)
		}
	}
}

func TestAPIE11WarningTokenEviction(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 16, 0, 0, 0, 0, time.UTC))
	wt := newWarningTokens()
	dig := warningDigest(http.MethodPost, "https://api.example.com", testEnvProd, testEnvProd, []WarningItem{{Code: "prod_write"}})

	var firstTok string
	var lastTok string
	for i := range maxWarningTokens + 1 {
		raw := []byte{byte(i + 1), 0xaa, 0xbb, 0xcc}
		tok := wt.issue(testOwnerConnA, testWSID, dig, raw, clk.Now())
		if i == 0 {
			firstTok = tok
		}
		lastTok = tok
		clk.Advance(time.Millisecond)
	}
	if wt.spend(firstTok, testOwnerConnA, testWSID, dig, clk.Now()) {
		t.Fatalf("earliest-expiring warning token should have been evicted")
	}
	if !wt.spend(lastTok, testOwnerConnA, testWSID, dig, clk.Now()) {
		t.Fatalf("newest warning token should still be valid")
	}
}

func TestAPIE05StatusReasonPhraseRedacted(t *testing.T) {
	t.Parallel()
	const (
		secRef = "status_sec"
		secVal = "reason/secret&val=999"
	)
	ln, err := (&net.ListenConfig{}).Listen(t.Context(), "tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("Listen: %v", err)
	}
	t.Cleanup(func() { closeQuietly(ln) })

	srvTask := supervise.Go(t.Context(), "test-status-reason-srv", func(_ context.Context) error {
		conn, aerr := ln.Accept()
		if aerr != nil {
			return nil
		}
		defer closeQuietly(conn)
		if req, rerr := http.ReadRequest(bufio.NewReader(conn)); rerr == nil {
			closeQuietly(req.Body)
		}
		resp := "HTTP/1.1 200 OK " + secVal + " " + url.QueryEscape(secVal) + "\r\nContent-Length: 2\r\n\r\nok"
		if _, werr := io.WriteString(conn, resp); werr != nil {
			return nil
		}
		return nil
	})
	t.Cleanup(func() {
		closeQuietly(ln)
		if werr := srvTask.Wait(); werr != nil {
			t.Errorf("srvTask: %v", werr)
		}
	})

	secrets := &countingSecretPort{values: map[string]string{secRef: secVal}}
	bindings := newFakeBindingStore()
	approveDevBinding(t, bindings, "stsec", secRef)
	svc, _ := newTransportTestService(t, &Options{Secrets: secrets, SecretBindings: bindings})
	seedEnv(t, svc, &Environment{
		Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev,
		Variables: []EnvVariable{{Name: "stsec", Secret: true, SecretRef: secRef, SecretScope: testScopeWorkspace}},
	})

	var statusText string
	sendErr := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev, InlineRequest: &Request{
			Schema: 1, Name: "reason-redact", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "http://" + ln.Addr().String() + "/?q={{stsec}}"},
		},
	}, func(ev ExchangeEvent) error {
		if ev.Received != nil && ev.Received.IsHead {
			statusText = ev.Received.StatusText
		}
		return nil
	})
	if sendErr != nil {
		t.Fatalf("Send: %v", sendErr)
	}
	if strings.Contains(statusText, secVal) || strings.Contains(statusText, url.QueryEscape(secVal)) {
		t.Fatalf("StatusText leaked secret: %q", statusText)
	}
}

var _ = redact.NewSecret
