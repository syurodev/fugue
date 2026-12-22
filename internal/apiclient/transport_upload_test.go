package apiclient

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

const (
	uploadSize      = 4 << 20
	uploadFirstRead = 1 << 10
)

// trackedBody counts closes. With a gate, reads after the first one wait for it, so the
// upload is certainly unfinished while the gate is shut.
type trackedBody struct {
	io.ReadCloser
	gate    <-chan struct{}
	reads   atomic.Int32
	read    atomic.Int64
	closes  atomic.Int32
	reading chan struct{}
	closed  chan struct{}
}

func newTrackedBody(rc io.ReadCloser, gate <-chan struct{}) *trackedBody {
	return &trackedBody{ReadCloser: rc, gate: gate, reading: make(chan struct{}), closed: make(chan struct{})}
}

func (b *trackedBody) Read(p []byte) (int, error) {
	if b.gate != nil {
		switch b.reads.Add(1) {
		case 1:
			defer close(b.reading)
			p = p[:min(len(p), uploadFirstRead)]
		default:
			select {
			case <-b.gate:
			case <-b.closed:
			}
		}
	}
	n, err := b.ReadCloser.Read(p)
	b.read.Add(int64(n))
	if errors.Is(err, io.EOF) {
		return n, io.EOF
	}
	if err != nil {
		return n, fmt.Errorf("read tracked body: %w", err)
	}
	return n, nil
}

func (b *trackedBody) Close() error {
	if b.closes.Add(1) == 1 {
		close(b.closed)
	}
	if err := b.ReadCloser.Close(); err != nil {
		return fmt.Errorf("close tracked body: %w", err)
	}
	return nil
}

// trackedFiles wraps every body file it opens; those from gateFrom on are gated.
type trackedFiles struct {
	fakeWSFiles
	gate     chan struct{}
	gateFrom int

	mu     sync.Mutex
	bodies []*trackedBody
}

func newTrackedFiles(t *testing.T, gateFrom int) *trackedFiles {
	t.Helper()
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, testPayloadFile), make([]byte, uploadSize), 0o600); err != nil {
		t.Fatalf("write payload: %v", err)
	}
	return &trackedFiles{fakeWSFiles: fakeWSFiles{root: dir}, gate: make(chan struct{}), gateFrom: gateFrom}
}

func (f *trackedFiles) OpenWorkspaceFile(ctx context.Context, ws, root, rel string, maxBytes int64) (io.ReadCloser, int64, error) {
	rc, size, err := f.fakeWSFiles.OpenWorkspaceFile(ctx, ws, root, rel, maxBytes)
	if err != nil {
		return nil, 0, err
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	var gate <-chan struct{}
	if len(f.bodies) >= f.gateFrom {
		gate = f.gate
	}
	body := newTrackedBody(rc, gate)
	f.bodies = append(f.bodies, body)
	return body, size, nil
}

func (f *trackedFiles) opened() []*trackedBody {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]*trackedBody(nil), f.bodies...)
}

func (f *trackedFiles) assertClosedOnce(t *testing.T, wantBodies int) {
	t.Helper()
	bodies := f.opened()
	if len(bodies) != wantBodies {
		t.Fatalf("opened %d bodies, want %d", len(bodies), wantBodies)
	}
	for i, b := range bodies {
		testutil.Await(t, b.closed)
		if n := b.closes.Load(); n != 1 {
			t.Fatalf("body %d closed %d times, want 1", i, n)
		}
	}
}

// newUploadService has a dev environment, so a POST sends without a confirmation warning.
func newUploadService(t *testing.T, files *trackedFiles) *Service {
	t.Helper()
	svc, _ := newTransportTestService(t, &Options{WorkspaceFiles: files})
	seedEnv(t, svc, &Environment{Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev})
	return svc
}

func uploadInput(url string) *SendInput {
	return &SendInput{
		WorkspaceID: testWSID, RootName: testRootMain, EnvironmentName: testEnvDev,
		InlineRequest: &Request{
			Schema: 1, Name: "upload", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodPost, URL: url, Body: &Body{Kind: BodyFile, FilePath: testPayloadFile}},
		},
	}
}

// earlyAnswer sends its response head before reading the upload, then reports what it read.
func earlyAnswer(w http.ResponseWriter, r *http.Request) {
	rc := http.NewResponseController(w)
	if err := rc.EnableFullDuplex(); err != nil {
		return
	}
	w.WriteHeader(http.StatusOK)
	if err := rc.Flush(); err != nil {
		return
	}
	n, err := io.Copy(io.Discard, r.Body)
	if _, werr := fmt.Fprintf(w, "read=%d complete=%t", n, err == nil); werr != nil {
		return
	}
}

func redirectThenEarlyAnswer(w http.ResponseWriter, r *http.Request) {
	if r.URL.Path != "/begin" {
		earlyAnswer(w, r)
		return
	}
	if _, err := io.Copy(io.Discard, r.Body); err != nil {
		return
	}
	http.Redirect(w, r, "/upload", http.StatusTemporaryRedirect)
}

func TestUploadBodyStaysOpenAfterEarlyResponse(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name   string
		path   string
		bodies int
	}{
		{"direct", "/upload", 1},
		{"after_307", "/begin", 2},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			srv := httptest.NewServer(http.HandlerFunc(redirectThenEarlyAnswer))
			t.Cleanup(srv.Close)
			files := newTrackedFiles(t, tc.bodies-1)
			svc := newUploadService(t, files)
			var got strings.Builder
			release := sync.OnceFunc(func() { close(files.gate) })
			err := svc.Send(t.Context(), uploadInput(srv.URL+tc.path), func(ev ExchangeEvent) error {
				if ev.Received != nil {
					release() // the response head is in: let the upload go on
					got.Write(ev.Received.Chunk)
				}
				return nil
			})
			if err != nil {
				t.Fatalf("Send: %v", err)
			}
			if want := fmt.Sprintf("read=%d complete=true", uploadSize); got.String() != want {
				t.Fatalf("response = %q, want %q", got.String(), want)
			}
			files.assertClosedOnce(t, tc.bodies)
		})
	}
}

func TestUploadBodyClosedOnceWhenSendFails(t *testing.T) {
	t.Parallel()
	t.Run("connection_refused", func(t *testing.T) {
		t.Parallel()
		srv := httptest.NewServer(http.NotFoundHandler())
		srv.Close()
		files := newTrackedFiles(t, 1)
		svc := newUploadService(t, files)
		if err := svc.Send(t.Context(), uploadInput(srv.URL), func(ExchangeEvent) error { return nil }); err == nil {
			t.Fatal("Send succeeded against a closed server")
		}
		files.assertClosedOnce(t, 1)
	})
	t.Run("stopped_before_send", func(t *testing.T) {
		t.Parallel()
		files := newTrackedFiles(t, 1)
		svc := newUploadService(t, files)
		stop := errcode.New(errcode.Internal, "stop")
		err := svc.Send(t.Context(), uploadInput("http://127.0.0.1:1"), func(ExchangeEvent) error { return stop })
		if !errors.Is(err, stop) {
			t.Fatalf("Send = %v, want the emit error", err)
		}
		files.assertClosedOnce(t, 1)
	})
	t.Run("canceled_mid_upload", func(t *testing.T) {
		t.Parallel()
		srv := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) {
			if _, err := io.Copy(io.Discard, r.Body); err != nil {
				return
			}
			<-r.Context().Done() // never answer: only the cancel ends the exchange
		}))
		t.Cleanup(srv.Close)
		files := newTrackedFiles(t, 0)
		svc := newUploadService(t, files)
		ctx, cancel := context.WithCancel(t.Context())
		defer cancel()
		done := make(chan error, 1)
		task := supervise.Go(t.Context(), "test-upload-cancel", func(context.Context) error {
			done <- svc.Send(ctx, uploadInput(srv.URL), func(ExchangeEvent) error { return nil })
			return nil
		})
		t.Cleanup(func() { testutil.Await(t, task.Done()) })
		testutil.Spin(t, "body file opened", func() bool { return len(files.opened()) == 1 })
		testutil.Await(t, files.opened()[0].reading)
		cancel()
		close(files.gate) // net/http waits for the write in progress before it returns
		if err := testutil.Await(t, done); err == nil {
			t.Fatal("canceled Send succeeded")
		}
		files.assertClosedOnce(t, 1)
	})
}

func TestUploadBodyClosedOnceWhenNoRequestIsMade(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct{ name, method, url string }{
		{"unparsable_url", http.MethodPost, "http://%zz"},
		{"bad_scheme", http.MethodPost, "ftp://127.0.0.1/x"},
		{"bad_method", "BAD METHOD", "http://127.0.0.1/x"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			body := newTrackedBody(io.NopCloser(strings.NewReader("x")), nil)
			conn := &httpConn{
				transport:  NewHTTPTransport(nil, nil, nil),
				in:         &TransportOpenInput{},
				currentPin: &PinnedTarget{IP: netip.MustParseAddr("127.0.0.1"), Port: "1"},
			}
			_, err := conn.Send(t.Context(), &OutboundMessage{
				Action: tc.method, TargetURL: redact.NewSecret(tc.url), Body: body, BodySize: 1,
			})
			if errcode.CodeOf(err) != errcode.APIClientInvalid {
				t.Fatalf("Send = %v, want apiclient.invalid", err)
			}
			if n := body.closes.Load(); n != 1 {
				t.Fatalf("closed %d times, want 1", n)
			}
		})
	}
}
