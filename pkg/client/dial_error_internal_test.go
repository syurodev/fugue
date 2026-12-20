package client

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"testing"

	"connectrpc.com/connect"
)

var (
	errUnrelated        = errors.New("something else")
	errH2NotEstablished = errors.New(h2NotEstablished)
)

// dialError splits "no host there" from "a host hung up on the probe" (FUG-438).
func TestDialErrorClassifiesTransportFailures(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct {
		err         error
		notRunning  bool
		unavailable bool
	}{
		"ENOENT":       {err: syscall.ENOENT, notRunning: true},
		"ECONNREFUSED": {err: syscall.ECONNREFUSED, notRunning: true},
		"ECONNRESET":   {err: syscall.ECONNRESET, unavailable: true},
		"EPIPE":        {err: syscall.EPIPE, unavailable: true},
		"EOF":          {err: io.EOF, unavailable: true},
		"unexpected":   {err: io.ErrUnexpectedEOF, unavailable: true},
		"h2 text":      {err: connect.NewError(connect.CodeUnavailable, errH2NotEstablished), unavailable: true},
		"wrapped":      {err: fmt.Errorf("post: %w", fmt.Errorf("read: %w", syscall.ECONNRESET)), unavailable: true},
		"unrelated":    {err: errUnrelated},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			got := dialError(tc.err)
			if errors.Is(got, ErrHostNotRunning) != tc.notRunning || errors.Is(got, ErrHostUnavailable) != tc.unavailable {
				t.Fatalf("dialError(%v) = %v, want notRunning=%v unavailable=%v", tc.err, got, tc.notRunning, tc.unavailable)
			}
			if !tc.notRunning && !tc.unavailable && !errors.Is(got, tc.err) {
				t.Fatalf("unrelated error changed: %v", got)
			}
		})
	}
}

// The HTTP/2 error has no errno and no exported value, so hostHungUp matches
// its text. A Go upgrade that rewords it must fail here, not in production.
func TestHTTP2NotEstablishedTextExistsInToolchain(t *testing.T) {
	t.Parallel()
	out, err := exec.CommandContext(t.Context(), "go", "env", "GOROOT").Output()
	if err != nil {
		t.Fatalf("locate the Go toolchain: %v", err)
	}
	root, err := os.OpenRoot(filepath.Join(strings.TrimSpace(string(out)), "src", "net", "http"))
	if err != nil {
		t.Fatalf("open the toolchain's HTTP source: %v", err)
	}
	t.Cleanup(func() {
		if cerr := root.Close(); cerr != nil {
			t.Logf("close: %v", cerr)
		}
	})
	want := []byte(`"` + h2NotEstablished + `"`)
	found := false
	err = fs.WalkDir(root.FS(), ".", func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return fmt.Errorf("walk %s: %w", path, err)
		}
		if found || d.IsDir() || !strings.HasSuffix(path, ".go") || strings.HasSuffix(path, "_test.go") {
			return nil
		}
		data, rerr := fs.ReadFile(root.FS(), path)
		if rerr != nil {
			return fmt.Errorf("read %s: %w", path, rerr)
		}
		found = bytes.Contains(data, want)
		return nil
	})
	if err != nil {
		t.Fatalf("scan the toolchain's HTTP/2 source: %v", err)
	}
	if !found {
		t.Fatalf("toolchain no longer defines %q: update h2NotEstablished", h2NotEstablished)
	}
}
