//go:build linux || darwin

package main

import (
	"bytes"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/pkg/client"
)

// serveImpostor serves a socket that other users can reach and counts what is
// asked of it (FUG-605).
func serveImpostor(t *testing.T) (string, *atomic.Int32) {
	t.Helper()
	socket := filepath.Join(serveDir(t), "impostor.sock")
	listener, err := (&net.ListenConfig{}).Listen(t.Context(), "unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(socket, 0o666); err != nil { //nolint:gosec // the wide mode is the case under test
		t.Fatal(err)
	}
	requests := &atomic.Int32{}
	srv := httptest.NewUnstartedServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		requests.Add(1)
		w.WriteHeader(http.StatusNotFound)
	}))
	if err := srv.Listener.Close(); err != nil {
		t.Fatal(err)
	}
	srv.Listener = listener
	var protos http.Protocols
	protos.SetUnencryptedHTTP2(true)
	srv.Config.Protocols = &protos
	srv.Start()
	t.Cleanup(srv.Close)
	return socket, requests
}

func TestCommandsRefuseAnUntrustedSocket(t *testing.T) {
	t.Parallel()
	withToken := config.MapEnv{app.SessionTokenEnv: bridgeTestToken}
	for name, run := range map[string]func(t *testing.T, socket string, errOut io.Writer) int{
		"exclusive": func(t *testing.T, socket string, errOut io.Writer) int {
			t.Helper()
			return RunExclusive(t.Context(), bytes.NewBuffer(nil), io.Discard, errOut, config.MapEnv{}, socket, []string{"sh", "-c", ":"}, testVersion)
		},
		"exclusive with a session token": func(t *testing.T, socket string, errOut io.Writer) int {
			t.Helper()
			return RunExclusive(t.Context(), bytes.NewBuffer(nil), io.Discard, errOut, withToken, socket, []string{"sh", "-c", ":"}, testVersion)
		},
		"task prune": func(t *testing.T, socket string, errOut io.Writer) int {
			t.Helper()
			return RunTaskPrune(t.Context(), io.Discard, errOut, config.MapEnv{}, socket, 0, testVersion)
		},
		"memory export": func(t *testing.T, socket string, errOut io.Writer) int {
			t.Helper()
			out := filepath.Join(t.TempDir(), "export.md")
			code := RunMemoryExport(t.Context(), io.Discard, errOut, config.MapEnv{}, "ws", out, socket, testVersion)
			if _, err := os.Lstat(out); !os.IsNotExist(err) {
				t.Errorf("an export file was written: %v", err)
			}
			return code
		},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			socket, requests := serveImpostor(t)
			var errOut bytes.Buffer
			if code := run(t, socket, &errOut); code != exitFailure {
				t.Errorf("exit = %d, want %d", code, exitFailure)
			}
			if got := errOut.String(); !strings.Contains(got, client.ErrUntrustedHost.Error()) || strings.Contains(got, bridgeTestToken) {
				t.Errorf("stderr = %q, want the untrusted host error without the token", got)
			}
			if n := requests.Load(); n != 0 {
				t.Errorf("the impostor got %d requests", n)
			}
		})
	}
}

// Not parallel: it replaces the default logger to read what the bridge says.
func TestBridgeNamesARefusedSocket(t *testing.T) { //nolint:paralleltest // slog.SetDefault is process-wide
	var logs bytes.Buffer
	previous := slog.Default()
	slog.SetDefault(slog.New(slog.NewJSONHandler(&logs, nil)))
	t.Cleanup(func() { slog.SetDefault(previous) })
	socket, requests := serveImpostor(t)
	var out bytes.Buffer
	code := RunBridge(t.Context(), strings.NewReader(""), &out, config.MapEnv{app.SessionTokenEnv: bridgeTestToken}, socket, "v")
	got := logs.String()
	if code != exitFailure || out.Len() != 0 || requests.Load() != 0 {
		t.Errorf("exit %d, output %q, %d requests, want a silent refusal", code, out.String(), requests.Load())
	}
	if !strings.Contains(got, "refused the host socket") || !strings.Contains(got, `"code":"permission_denied"`) || strings.Contains(got, bridgeTestToken) {
		t.Errorf("log = %s, want permission_denied for the socket, without the token", got)
	}
}
