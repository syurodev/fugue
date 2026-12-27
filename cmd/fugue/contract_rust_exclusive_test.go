package main

import (
	"bytes"
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"

	"github.com/syurodev/fugue/internal/testutil"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// `fugue exclusive` inside a session (FUG-669): the scripted vendor runs it as
// a child of its own, with the session token it was given, on both hosts. It
// shares the one slot of the host config with a client of the user.

const (
	contractExclusive    = "contract exclusive "
	contractExclusiveArg = "contract-exclusive-fugue"
	exclusiveAnswer      = "contract-exclusive-answer-"
	// The command under the slot says it runs, then waits at its pipe.
	exclusiveRan = "contract-exclusive-ran-"
	exclusiveGo  = "contract-exclusive-go-"
	// One run ends by itself, the other one's session is closed over it.
	exclusiveEnds   = "1"
	exclusiveClosed = "2"
)

// exclusiveScript is the command of the run name. The pipe is named in the
// script itself, so that nothing from a prompt is run; the vendor's PATH holds
// its scripted claude alone, so the shell waits by itself.
func exclusiveScript(name string) (string, bool) {
	switch name {
	case exclusiveEnds:
		return "echo x > ../" + exclusiveRan + exclusiveEnds + "; read line < ../" + exclusiveGo + exclusiveEnds + "; echo built; exit 7", true
	case exclusiveClosed:
		return "echo x > ../" + exclusiveRan + exclusiveClosed + "; read line < ../" + exclusiveGo + exclusiveClosed, true
	default:
		return "", false
	}
}

// playExclusive is the vendor's side: `fugue exclusive`, which is this binary
// running the command's own code. It answers what ends the turn, in a length of
// its own for each prompt (see memoryReply).
//
// The first command is waited for and what it came to is published. The second
// stays behind, as a command in the background of a turn does: the turn ends and
// the session is closed over it.
func playExclusive(line string) string {
	_, rest, _ := strings.Cut(line, contractExclusive)
	name, _, _ := strings.Cut(rest, `"`)
	_, args, ok := fugueServerOf(os.Args)
	exe, err := os.Executable()
	script, known := exclusiveScript(name)
	if !ok || !known || err != nil {
		publish(exclusiveAnswer+exclusiveEnds, "the vendor cannot run it")
		return "exclusive?"
	}
	left := name == exclusiveClosed
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	if left {
		ctx = context.WithoutCancel(ctx)
	}
	defer cancel()
	cmd := selfCommand(ctx, exe, contractExclusiveArg)
	cmd.Args = append(cmd.Args, exclusiveCommand, exclusiveSocketFlag, args[len(args)-1], "--", "/bin/sh", "-c", script)
	if left {
		// Its output goes nowhere: the vendor's own is the protocol.
		if err := cmd.Start(); err != nil {
			publish(exclusiveAnswer+name, fmt.Sprint("did not start: ", err))
		}
		return "exclusive, left running"
	}
	var said bytes.Buffer
	cmd.Stdout, cmd.Stderr = &said, &said
	if err := cmd.Run(); cmd.ProcessState == nil {
		publish(exclusiveAnswer+name, fmt.Sprint("did not start: ", err))
	} else {
		publish(exclusiveAnswer+name, fmt.Sprintf("exit %d\n%s", cmd.ProcessState.ExitCode(), said.String()))
	}
	return "exclusive"
}

// exclusiveCases is slow as the cases with a vendor are, and by one close more:
// a session closed over a running command takes the whole vendor stop.
func exclusiveCases() []contractCase {
	return []contractCase{{
		name: "fugue exclusive in a session", hostConfig: oneHeavySlot, build: buildSessionBridge, seed: seedExclusive,
		run: runSessionExclusive, stored: goView,
	}}
}

// buildSessionBridge: fugue-hostd gives a session no token without the bridge
// beside it.
func buildSessionBridge(t *testing.T) {
	t.Helper()
	testutil.BuildCore(t, filepath.Join("..", "..", "core"), "fugue-mcp-bridge", sessionBridgeVersion)
}

func seedExclusive(t *testing.T, dataDir string) {
	t.Helper()
	seedVendor(t, dataDir)
	for _, name := range []string{exclusiveEnds, exclusiveClosed} {
		if err := syscall.Mkfifo(filepath.Join(filepath.Dir(dataDir), exclusiveGo+name), 0o600); err != nil {
			t.Fatal(err)
		}
	}
}

// besideHost is a file the scripted vendor of h wrote or waits at.
func (h *contractHost) besideHost(name string) string {
	return filepath.Join(filepath.Dir(h.dataDir), filepath.Base(name))
}

// appears waits until the vendor's side has written name, to its end.
func (h *contractHost) appears(name string) {
	h.t.Helper()
	testutil.Poll(h.t, name, func() bool {
		h.boundedExclusive()
		raw, err := os.ReadFile(h.besideHost(name))
		return err == nil && bytes.HasSuffix(raw, []byte("\n"))
	})
}

// boundedExclusive is bounded, telling what the vendor saw `fugue exclusive` do.
func (h *contractHost) boundedExclusive() {
	h.t.Helper()
	if h.context().Err() == nil {
		return
	}
	said, err := filepath.Glob(h.besideHost(exclusiveAnswer + "*"))
	for _, path := range said {
		raw, readErr := os.ReadFile(filepath.Clean(path))
		h.t.Logf("%s: %s %v", filepath.Base(path), raw, readErr)
	}
	if err != nil {
		h.t.Log(err)
	}
	h.bounded()
}

// appearsSoon reports whether name turns up while a stream would have answered.
func (h *contractHost) appearsSoon(name string) bool {
	h.t.Helper()
	ctx, cancel := context.WithTimeout(h.context(), quietFor)
	defer cancel()
	<-ctx.Done()
	h.bounded()
	_, err := os.Stat(h.besideHost(name))
	return err == nil
}

// endCommand lets the command at the pipe of name end; false while none waits.
func (h *contractHost) endCommand(name string) bool {
	pipe, err := os.OpenFile(h.besideHost(exclusiveGo+name), os.O_WRONLY|syscall.O_NONBLOCK, 0)
	return err == nil && pipe.Close() == nil
}

// holdCommand keeps the pipe of name open, so that the command waits at it until
// the test ends, however it ends.
func (h *contractHost) holdCommand(name string) {
	h.t.Helper()
	pipe, err := os.OpenFile(h.besideHost(exclusiveGo+name), os.O_RDWR, 0)
	if err != nil {
		h.t.Fatalf("hold the pipe of the command: %v", err)
	}
	h.t.Cleanup(func() {
		if err := pipe.Close(); err != nil {
			h.t.Errorf("let the command go: %v", err)
		}
	})
}

func runSessionExclusive(h *contractHost) {
	conn, vendors := h.vendorClient()
	h.unlock(conn)
	started := contractCall(h, "start", vendors.StartSession, startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace))
	id := started.GetSession().GetSessionId()
	h.releaseInit(vendors)
	user := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	ask := func() *contractStream {
		return contractOpen(h, user.host.AcquireHeavySlot, &hostv1.AcquireHeavySlotRequest{})
	}
	send := func(name string) {
		contractCall(h, "send "+name, vendors.Send, &vendorsv1.SendRequest{CommandId: "exclusive-" + name, SessionId: id, Text: contractExclusive + name})
	}

	mine := ask()
	h.record("the user's command", mine.next())
	send(exclusiveEnds)
	h.record("the session's command runs beside the user's", h.appearsSoon(exclusiveRan+exclusiveEnds))
	mine.cancel()
	h.appears(exclusiveRan + exclusiveEnds)
	next := ask()
	h.record("the user while the session holds", next.unprompted())
	testutil.Poll(h.t, "the session's command to wait at its pipe", func() bool {
		h.boundedExclusive()
		return h.endCommand(exclusiveEnds)
	})
	h.record("the user after the session's command", next.next())
	next.cancel()
	h.appears(exclusiveAnswer + exclusiveEnds)
	h.record("what the session's command came to", h.vendorAnswer(exclusiveAnswer+exclusiveEnds))
	h.awaitState(vendors, "ready")

	// Closed while its command holds the slot. A host that stops the vendor's tree
	// alone leaves the command to run: it is in a process group of its own.
	h.holdCommand(exclusiveClosed)
	send(exclusiveClosed)
	h.appears(exclusiveRan + exclusiveClosed)
	h.awaitState(vendors, "ready")
	over := ask()
	h.record("the user while the closing session holds", over.unprompted())
	contractCall(h, "close", vendors.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: "exclusive-close", SessionId: id})
	h.record("the user after the close", over.next())
	over.cancel()
}
