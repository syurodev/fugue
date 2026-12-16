package apiclient

import (
	"bytes"
	"compress/flate"
	"compress/gzip"
	"compress/zlib"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/andybalholm/brotli"
	"github.com/klauspost/compress/zstd"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	testWSID           = "ws-1"
	testScopeWorkspace = "workspace"
	testEnvProd        = "prod"
	testEnvStg         = "stg"
	testRootMain       = "main"
	testPayloadFile    = "payload.bin"
)

var errFakeDNS = errcode.New(errcode.APIClientDNSFailed, "nxdomain")

func writeAndClose(t *testing.T, w io.WriteCloser, data []byte) {
	t.Helper()
	if _, err := w.Write(data); err != nil {
		t.Fatalf("write compressed payload: %v", err)
	}
	if err := w.Close(); err != nil {
		t.Fatalf("close compressor: %v", err)
	}
}

func compressPayload(t *testing.T, enc string, data []byte) []byte {
	t.Helper()
	var buf bytes.Buffer
	switch enc {
	case "gzip":
		writeAndClose(t, gzip.NewWriter(&buf), data)
	case "deflate":
		writeAndClose(t, zlib.NewWriter(&buf), data)
	case "raw-deflate":
		w, err := flate.NewWriter(&buf, flate.BestCompression)
		if err != nil {
			t.Fatalf("flate.NewWriter: %v", err)
		}
		writeAndClose(t, w, data)
	case "br":
		writeAndClose(t, brotli.NewWriter(&buf), data)
	case "zstd":
		w, err := zstd.NewWriter(&buf)
		if err != nil {
			t.Fatalf("zstd.NewWriter: %v", err)
		}
		writeAndClose(t, w, data)
	}
	return buf.Bytes()
}

func TestAPIE09DecompressionBombAndLimits(t *testing.T) {
	t.Parallel()
	plain := []byte("hello compressed world")
	for _, enc := range []string{"gzip", "deflate", "br", "zstd"} {
		payload := compressPayload(t, enc, plain)
		rc, err := openResponseDecoder(io.NopCloser(bytes.NewReader(payload)), enc, DefaultMaxResponseBytes)
		if err != nil {
			t.Fatalf("open %s: %v", enc, err)
		}
		got, rerr := io.ReadAll(rc)
		closeQuietly(rc)
		if rerr != nil || !bytes.Equal(got, plain) {
			t.Fatalf("%s decode = (%q, %v), want %q", enc, got, rerr, plain)
		}
	}

	bomb := compressPayload(t, "gzip", bytes.Repeat([]byte("0"), 256*1024))
	rc, err := openResponseDecoder(io.NopCloser(bytes.NewReader(bomb)), "gzip", DefaultMaxResponseBytes)
	if err != nil {
		t.Fatalf("open bomb: %v", err)
	}
	_, err = io.ReadAll(rc)
	closeQuietly(rc)
	if errcode.CodeOf(err) != errcode.APIClientDecompressionBomb {
		t.Fatalf("ratio bomb err = %v, want apiclient.decompression_bomb", err)
	}

	rc, err = openResponseDecoder(io.NopCloser(bytes.NewReader(bytes.Repeat([]byte("a"), 2048))), "", 1024)
	if err != nil {
		t.Fatalf("open cap: %v", err)
	}
	_, err = io.ReadAll(rc)
	closeQuietly(rc)
	if errcode.CodeOf(err) != errcode.APIClientDecompressionBomb {
		t.Fatalf("absolute cap err = %v, want apiclient.decompression_bomb", err)
	}
}

func TestAPIE09PreviewCapAndStreamToFile(t *testing.T) {
	t.Parallel()
	fullBody := strings.Repeat("X", 4096)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
		if _, err := io.WriteString(w, fullBody); err != nil {
			return
		}
	}))
	t.Cleanup(srv.Close)

	saveDir := t.TempDir()
	savePath := filepath.Join(saveDir, "resp.bin")
	outside := filepath.Join(t.TempDir(), "out.bin")
	linkPath := filepath.Join(saveDir, "link.bin")
	if err := os.Symlink(outside, linkPath); err != nil {
		t.Fatalf("symlink: %v", err)
	}

	svc, _ := newTransportTestService(t, &Options{PreviewCapBytes: 1024, MaxResponseBytes: 1024 * 1024})
	var preview bytes.Buffer
	var closed *ClosedEvent
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, SaveBodyPath: savePath, InlineRequest: &Request{
			Schema: 1, Name: "stream", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL},
		},
	}, func(ev ExchangeEvent) error {
		if ev.Received != nil && len(ev.Received.Chunk) > 0 {
			preview.Write(ev.Received.Chunk)
		}
		if ev.Closed != nil {
			closed = ev.Closed
		}
		return nil
	})
	if err != nil {
		t.Fatalf("Send stream to file: %v", err)
	}
	if preview.Len() != 1024 || closed == nil || !closed.BodyTruncated || !closed.SavedToFile {
		t.Fatalf("preview=%d closed=%+v, want 1024 truncated & saved", preview.Len(), closed)
	}
	assertSavedFileMatches(t, saveDir, "resp.bin", fullBody)
	assertBadSavePathsRefused(t, svc, srv.URL, saveDir, linkPath)
}

func assertSavedFileMatches(t *testing.T, saveDir, name, want string) {
	t.Helper()
	root, rerr := os.OpenRoot(saveDir)
	if rerr != nil {
		t.Fatalf("OpenRoot: %v", rerr)
	}
	defer closeQuietly(root)
	diskBytes, err := root.ReadFile(name)
	if err != nil || string(diskBytes) != want {
		t.Fatalf("saved file len=%d err=%v, want %d", len(diskBytes), err, len(want))
	}
}

func assertBadSavePathsRefused(t *testing.T, svc *Service, srvURL, saveDir, linkPath string) {
	t.Helper()
	for _, bad := range []string{saveDir, linkPath, "relative.bin"} {
		err := svc.Send(t.Context(), &SendInput{
			WorkspaceID: testWSID, SaveBodyPath: bad, InlineRequest: &Request{
				Schema: 1, Name: "bad-save", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: srvURL},
			},
		}, func(ExchangeEvent) error { return nil })
		if errcode.CodeOf(err) != errcode.APIClientSavePathInvalid {
			t.Fatalf("bad save path %q: got %v, want apiclient.save_path_invalid", bad, err)
		}
	}
}

func TestAPIE10TLSVerificationAndPhaseErrors(t *testing.T) {
	t.Parallel()
	tlsSrv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(tlsSrv.Close)

	svc, _ := newTransportTestService(t, &Options{})
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, InlineRequest: &Request{
			Schema: 1, Name: "tls-strict", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: tlsSrv.URL},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientTLSFailed {
		t.Fatalf("strict TLS err = %v, want apiclient.tls_failed", err)
	}

	noVerify := false
	var connEv *ConnectedEvent
	var closeEv *ClosedEvent
	err = svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, ConfirmWarnings: true, InlineRequest: &Request{
			Schema: 1, Name: "tls-insecure", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: tlsSrv.URL, Settings: &HTTPSettings{VerifyTLS: &noVerify}},
		},
	}, func(ev ExchangeEvent) error {
		if ev.Connected != nil {
			connEv = ev.Connected
		}
		if ev.Closed != nil {
			closeEv = ev.Closed
		}
		return nil
	})
	if err != nil || connEv == nil || !connEv.InsecureTLS || closeEv == nil || !closeEv.InsecureTLS {
		t.Fatalf("insecure user TLS: err=%v conn=%+v close=%+v", err, connEv, closeEv)
	}

	err = svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Caller: CallerAgent, ConfirmWarnings: true, InlineRequest: &Request{
			Schema: 1, Name: "tls-agent", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: tlsSrv.URL, Settings: &HTTPSettings{VerifyTLS: &noVerify}},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientTLSFailed && errcode.CodeOf(err) != errcode.APIClientEgressBlocked {
		t.Fatalf("agent insecure TLS = %v, want tls_failed or egress_blocked", err)
	}

	res := &fakeResolver{err: errFakeDNS}
	dnsSvc, _ := newTransportTestService(t, &Options{Resolver: res})
	err = dnsSvc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, InlineRequest: &Request{
			Schema: 1, Name: "dns-fail", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "https://nope.invalid/"},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientDNSFailed {
		t.Fatalf("DNS fail err = %v, want apiclient.dns_failed", err)
	}
}

func TestAPIE11UserWarningsAndSecretBindingApproval(t *testing.T) {
	t.Parallel()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(srv.Close)

	const (
		refGH  = "gh_tok"
		valGH  = "ghp_secret_value_123456"
		reqNam = "prod-write"
	)
	secrets := &countingSecretPort{values: map[string]string{refGH: valGH}}
	bindings := newFakeBindingStore()
	svc, _ := newTransportTestService(t, &Options{Secrets: secrets, SecretBindings: bindings})
	seedEnv(t, svc, &Environment{
		Schema: 1, Name: testEnvProd, EnvLabel: testEnvProd,
		Variables: []EnvVariable{{Name: testVarToken, Secret: true, SecretRef: refGH, SecretScope: testScopeWorkspace}},
	})
	seedEnv(t, svc, &Environment{
		Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev,
		Variables: []EnvVariable{{Name: testVarToken, Secret: true, SecretRef: refGH, SecretScope: testScopeWorkspace}},
	})

	prodReq := &Request{
		Schema: 1, Name: reqNam, Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodPost, URL: srv.URL + "/do?t={{token}}"},
	}
	assertProdWarningBlocksUnconfirmed(t, svc, prodReq, secrets, valGH)
	assertBindingUnapprovedStopsBeforeOpen(t, svc, prodReq, secrets, srv.URL, refGH, valGH)
	assertBindingPerEnvAndRefChange(t, svc, prodReq, srv.URL, refGH)
	assertMetadataWarningNonDisableable(t)
}

func assertProdWarningBlocksUnconfirmed(t *testing.T, svc *Service, req *Request, secrets *countingSecretPort, secretVal string) {
	t.Helper()
	var warnEv *WarningRequiredEvent
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, EnvironmentName: testEnvProd, InlineRequest: req,
	}, func(ev ExchangeEvent) error {
		if ev.WarningRequired != nil {
			warnEv = ev.WarningRequired
		}
		return nil
	})
	if err != nil || warnEv == nil || warnEv.EnvLabel != testEnvProd || strings.Contains(warnEv.DisplayURL, secretVal) {
		t.Fatalf("prod warning = (err=%v, ev=%+v)", err, warnEv)
	}
	if secrets.calls.Load() != 0 {
		t.Fatalf("unconfirmed warning must not open secrets")
	}
}

func assertBindingUnapprovedStopsBeforeOpen(t *testing.T, svc *Service, req *Request, secrets *countingSecretPort, srvURL, ref, secretVal string) {
	t.Helper()
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, EnvironmentName: testEnvProd, ConfirmWarnings: true, InlineRequest: req,
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientSecretBindingUnapproved {
		t.Fatalf("unapproved binding = %v, want apiclient.secret_binding_unapproved", err)
	}
	if secrets.calls.Load() != 0 {
		t.Fatalf("unapproved binding must stop before SecretPort is called, calls=%d", secrets.calls.Load())
	}
	msg := err.Error()
	u, uerr := url.Parse(srvURL)
	if uerr != nil {
		t.Fatalf("url.Parse: %v", uerr)
	}
	if !strings.Contains(msg, ref) || !strings.Contains(msg, u.Host) || strings.Contains(msg, secretVal) {
		t.Fatalf("binding prompt message invalid: %q", msg)
	}
}

func assertBindingPerEnvAndRefChange(t *testing.T, svc *Service, req *Request, srvURL, ref string) {
	t.Helper()
	if appErr := svc.ApproveSecretBinding(t.Context(), &SecretBinding{
		WorkspaceID: testWSID, EnvironmentName: testEnvDev, VariableName: testVarToken, SecretRef: ref, SecretScope: testScopeWorkspace,
	}); appErr != nil {
		t.Fatalf("approve dev: %v", appErr)
	}
	err := svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, EnvironmentName: testEnvProd, ConfirmWarnings: true, InlineRequest: req,
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientSecretBindingUnapproved {
		t.Fatalf("prod must not inherit dev approval, got %v", err)
	}
	seedEnv(t, svc, &Environment{
		Schema: 1, Name: "dev2", EnvLabel: testEnvDev,
		Variables: []EnvVariable{{Name: testVarToken, Secret: true, SecretRef: "other_tok", SecretScope: testScopeWorkspace}},
	})
	err = svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, EnvironmentName: "dev2", InlineRequest: &Request{
			Schema: 1, Name: "changed-ref", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: srvURL + "/do?t={{token}}"},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientSecretBindingUnapproved {
		t.Fatalf("changed secret_ref must ask again, got %v", err)
	}
}

func assertMetadataWarningNonDisableable(t *testing.T) {
	t.Helper()
	metaRes := &fakeResolver{answers: [][]net.IPAddr{{{IP: net.ParseIP("169.254.169.254")}}}}
	metaSvc, _ := newTransportTestService(t, &Options{Resolver: metaRes})
	var metaWarn *WarningRequiredEvent
	err := metaSvc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, InlineRequest: &Request{
			Schema: 1, Name: "meta", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "http://metadata.example/latest"},
		},
	}, func(ev ExchangeEvent) error {
		if ev.WarningRequired != nil {
			metaWarn = ev.WarningRequired
		}
		return nil
	})
	if err != nil || metaWarn == nil || len(metaWarn.Warnings) == 0 || metaWarn.Warnings[0].CanDisable || metaWarn.Warnings[0].Code != "metadata_address" {
		t.Fatalf("metadata warning = (err=%v, ev=%+v)", err, metaWarn)
	}
}
