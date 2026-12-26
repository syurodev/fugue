//go:build unix

package main

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"io/fs"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/testutil"
)

// TestRustHostDrainForgetsItsFile: a host that drains is announced no longer, while it
// still answers. A request whose body has not come holds the drain open.
func TestRustHostDrainForgetsItsFile(t *testing.T) {
	t.Parallel()
	for _, kind := range []string{probeGoHost, probeRustHost} {
		t.Run(kind, func(t *testing.T) {
			t.Parallel()
			s := newScratch(t, kind, "")
			p := startProc(t, hostCommand(t, kind, s, testServe))
			socket := awaitServing(t, p, s.dataDir).SocketPath
			held, answers := holdRequest(t, socket)

			terminate(t, p)
			testutil.Poll(t, "host.json gone", func() bool {
				_, err := os.Stat(filepath.Join(s.dataDir, "host.json"))
				return errors.Is(err, fs.ErrNotExist)
			})
			// The request still under way is answered: the file went before the drain ended.
			if _, err := fmt.Fprintf(held, "%-*s", heldBody, `{"clientKind":"CLIENT_KIND_CLI","apiVersions":["v1"]}`); err != nil {
				t.Fatalf("write the body after host.json went: %v", err)
			}
			line, err := answers.ReadString('\n')
			for err == nil && strings.TrimSpace(line) == "" {
				line, err = answers.ReadString('\n')
			}
			if err != nil || !strings.HasPrefix(line, "HTTP/1.1 ") {
				t.Fatalf("no answer to the held request: %q %v", line, err)
			}

			contractCloseQuietly(held)
			if code := exitCodeOf(t, p); code != exitOK {
				t.Fatalf("the host exited %d: %s", code, p.stderr.String())
			}
		})
	}
}

// heldBody is the length of the body holdRequest announces.
const heldBody = 64

// holdRequest starts a request and keeps its body back: it is under way once
// the host asks for the body.
func holdRequest(t *testing.T, socket string) (net.Conn, *bufio.Reader) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), contractTimeout)
	defer cancel()
	conn, err := new(net.Dialer).DialContext(ctx, "unix", socket)
	if err != nil {
		t.Fatalf("dial: %v", err)
	}
	t.Cleanup(func() { contractCloseQuietly(conn) })
	const head = "POST /fugue.host.v1.HostService/Hello HTTP/1.1\r\nHost: fugue\r\n" +
		"Content-Type: application/json\r\nContent-Length: %d\r\nExpect: 100-continue\r\n\r\n"
	if _, err := fmt.Fprintf(conn, head, heldBody); err != nil {
		t.Fatalf("write the head: %v", err)
	}
	if deadline, ok := ctx.Deadline(); ok {
		if err := conn.SetReadDeadline(deadline); err != nil {
			t.Fatalf("deadline: %v", err)
		}
	}
	answers := bufio.NewReader(conn)
	line, err := answers.ReadString('\n')
	if err != nil || !strings.HasPrefix(line, "HTTP/1.1 100") {
		t.Fatalf("the host did not ask for the body: %q %v", line, err)
	}
	return conn, answers
}
