package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// What a vendor's own process tree may do with the Host API, and what a host
// that ends leaves of it (FUG-621). The scripted vendor finds what a case asks
// of it in flag files beside its workspace, which is its working directory.

const (
	contractKnockArg = "contract-knock"
	contractKnocks   = "contract knock"
	// The flags a case leaves, and what the vendor writes back.
	flagKnock         = "contract-knock-flag"
	flagStubborn      = "contract-stubborn-flag"
	flagStubbornStart = "contract-stubborn-start-flag"
	answerStart       = "contract-knock-start"
	answerTurn        = "contract-knock-turn"
	vendorPIDFile     = "contract-vendor-pid"
	vendorChildFile   = "contract-vendor-child-pid"
)

// besideWorkspace is a file of the scratch home, seen from the vendor.
func besideWorkspace(name string) string { return filepath.Join("..", filepath.Base(name)) }

func flagged(name string) bool {
	_, err := os.Stat(besideWorkspace(name))
	return err == nil
}

// contractVendorStart is what the scripted vendor does before its init line,
// that is while the host is still starting it. It returns what the vendor does
// after its input ended.
func contractVendorStart() (linger func()) {
	linger = func() {}
	if flagged(flagLimit) {
		publishLimit()
	}
	if flagged(flagHomes) {
		noteVendorHome()
	}
	if flagged(flagKnock) {
		knockFromAChild(answerStart)
	}
	if !flagged(flagStubborn) && !flagged(flagStubbornStart) {
		return linger
	}
	// A vendor that ignores being asked to end: only SIGKILL ends it. It ends by
	// itself after twice the hang budget, so that no test sees it gone for that
	// reason, and a failed one leaves nothing behind.
	signal.Ignore(os.Interrupt, syscall.SIGTERM)
	linger = func() {
		ctx, cancel := context.WithTimeout(context.Background(), 2*testutil.HangTimeout)
		defer cancel()
		<-ctx.Done()
	}
	startStubbornChild()
	publish(vendorPIDFile, strconv.Itoa(os.Getpid()))
	if flagged(flagStubbornStart) {
		// The init line never comes, so the start never answers.
		linger()
		os.Exit(1)
	}
	return linger
}

// startStubbornChild leaves a child in the vendor's tree that outlives a vendor
// which alone is killed. It inherits the ignored signals.
func startStubbornChild() {
	// Longer than the hang budget, so that no test sees it gone for having ended.
	child := exec.CommandContext(context.Background(), "/bin/sleep", "600")
	if err := child.Start(); err != nil {
		os.Exit(1)
	}
	publish(vendorChildFile, strconv.Itoa(child.Process.Pid))
}

// publish writes a line into a file beside the workspace; a reader that finds
// no newline yet reads again.
func publish(name, content string) {
	if err := os.WriteFile(besideWorkspace(name), []byte(content+"\n"), 0o600); err != nil { // #nosec G703 -- a name of this package, taken by its base
		os.Exit(1)
	}
}

// knockFromAChild has a child process of the vendor say hello to the host, and
// publishes the host's answer.
func knockFromAChild(answer string) {
	out, err := knockChild()
	if err != nil {
		os.Exit(1)
	}
	publish(answer, out)
}

// selfCommand runs the binary at path with arg, as procCommand does.
func selfCommand(ctx context.Context, path, arg string) *exec.Cmd {
	cmd := exec.CommandContext(ctx, path)
	cmd.Args = append(cmd.Args, arg)
	return cmd
}

func knockChild() (string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	defer cancel()
	exe, err := os.Executable()
	if err != nil {
		return "", fmt.Errorf("find the test binary: %w", err)
	}
	out, err := selfCommand(ctx, exe, contractKnockArg).Output()
	if err != nil {
		return "", fmt.Errorf("run the child: %w", err)
	}
	return string(out), nil
}

// contractKnock is the child: it says hello as a local client would.
func contractKnock() {
	record, err := client.ReadTrustedHostFile(filepath.Join("..", "d"))
	if err != nil {
		os.Exit(1)
	}
	if _, err := os.Stdout.WriteString(helloAnswer(record.SocketPath)); err != nil {
		os.Exit(1)
	}
}

// helloAnswer is what the host at sock says to a hello of this process.
func helloAnswer(sock string) string {
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	defer cancel()
	hc := unixHTTP(sock)
	defer hc.CloseIdleConnections()
	_, err := probeUnary[hostv1.HelloRequest, hostv1.HelloResponse](
		ctx, hc, hostv1connect.HostServiceHelloProcedure, helloAs(hostv1.ClientKind_CLIENT_KIND_CLI, "v1"))
	if err != nil {
		return connect.CodeOf(err).String()
	}
	return "accepted"
}

func seedFlag(flag string) func(*testing.T, string) {
	return func(t *testing.T, dataDir string) {
		t.Helper()
		seedVendor(t, dataDir)
		if err := os.WriteFile(filepath.Join(filepath.Dir(dataDir), flag), nil, 0o600); err != nil {
			t.Fatal(err)
		}
	}
}

// vendorAnswer reads what the scripted vendor published.
func (h *contractHost) vendorAnswer(name string) string {
	h.t.Helper()
	raw, err := os.ReadFile(filepath.Join(filepath.Dir(h.dataDir), filepath.Base(name)))
	if err != nil {
		h.t.Fatalf("the vendor of the %s host published no %s: %v", h.kind, name, err)
	}
	return strings.TrimSuffix(string(raw), "\n")
}

// runVendorKnock has a child of the vendor try to become a client, while the
// session starts and while it runs a turn.
func runVendorKnock(h *contractHost) {
	conn, vendors := h.vendorClient()
	h.unlock(conn)
	started := contractCall(h, "start", vendors.StartSession, startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace))
	id := started.GetSession().GetSessionId()
	h.releaseInit(vendors)
	refused := func(step, answer string) {
		h.record(step, answer)
		if answer != connect.CodePermissionDenied.String() {
			h.t.Errorf("the %s host answered a child of its vendor %s: %s", h.kind, step, answer)
		}
	}
	refused("while the session starts", h.vendorAnswer(answerStart))
	contractCall(h, "send", vendors.Send, &vendorsv1.SendRequest{CommandId: "send-1", SessionId: id, Text: contractKnocks})
	h.awaitState(vendors, "ready")
	refused("while the session runs", h.vendorAnswer(answerTurn))
	contractCall(h, "close", vendors.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: "close-1", SessionId: id})
	h.awaitState(vendors, "closed")
}

// vendorHost is a fugue-hostd with an unlocked vault, driven without recording:
// there is no Go host to compare it with.
func vendorHost(t *testing.T, flag string) (*proc, scratch, vendorsv1connect.VendorServiceClient) {
	t.Helper()
	coreBinary(t, "fugue-hostd")
	s := newScratch(t, probeRustHost, "")
	seedFlag(flag)(t, s.dataDir)
	p := spawnHost(t, probeRustHost, s)
	return p, s, unlockedVendors(t, p, s)
}

// unlockedVendors is the vendor service of the host p, its vault unlocked.
func unlockedVendors(t *testing.T, p *proc, s scratch) vendorsv1connect.VendorServiceClient {
	t.Helper()
	hc := probeHTTP(t, awaitServing(t, p, s.dataDir).SocketPath)
	hello := helloAs(hostv1.ClientKind_CLIENT_KIND_APP, "v1")
	if _, err := hostv1connect.NewHostServiceClient(hc, probeBaseURL).Hello(t.Context(), connect.NewRequest(hello)); err != nil {
		t.Fatalf("hello: %v", err)
	}
	unlock := unlockWith(cheapvault.MasterPassword)
	if _, err := vaultv1connect.NewVaultServiceClient(hc, probeBaseURL).Unlock(t.Context(), connect.NewRequest(unlock)); err != nil {
		t.Fatalf("unlock: %v", err)
	}
	return vendorsv1connect.NewVendorServiceClient(hc, probeBaseURL)
}

// stopAndRequireGone ends the host as a service manager does, with one SIGTERM or
// with a second one while it drains, and requires that the vendor, which
// ignores SIGINT and SIGTERM, is gone when the host is.
func stopAndRequireGone(t *testing.T, p *proc, s scratch, signals int) {
	t.Helper()
	pid := publishedPID(t, s, vendorPIDFile)
	child := publishedPID(t, s, vendorChildFile)
	defer testutil.Poll(t, "the vendor's child to be gone", func() bool { return errors.Is(syscall.Kill(child, 0), syscall.ESRCH) })
	t.Cleanup(func() {
		// A failed run must not leave this stubborn vendor of its own behind.
		if !t.Failed() {
			return
		}
		for _, left := range []int{pid, child} {
			if err := syscall.Kill(left, syscall.SIGKILL); err != nil {
				t.Logf("kill what the vendor left behind: %v", err)
			}
		}
	})
	terminate(t, p)
	if signals > 1 {
		testutil.Poll(t, "the host to drain", func() bool { return hostLogged(s.dataDir, "stop signal; draining") })
		terminate(t, p)
	}
	if code := exitCodeOf(t, p); code != exitOK {
		t.Errorf("the host exited %d: %s", code, p.stderr.String())
	}
	if signals == 1 {
		// The host waited for the stop: nothing is left when it exits.
		if err := syscall.Kill(pid, 0); !errors.Is(err, syscall.ESRCH) {
			t.Errorf("the vendor outlived the host: %v", err)
		}
		return
	}
	// Killed on the way out and reaped by whoever inherits it.
	testutil.Poll(t, "the vendor to be gone", func() bool { return errors.Is(syscall.Kill(pid, 0), syscall.ESRCH) })
}

func terminate(t *testing.T, p *proc) {
	t.Helper()
	if err := p.cmd.Process.Signal(syscall.SIGTERM); err != nil {
		t.Fatalf("signal the host: %v", err)
	}
}

// hostLogged says whether a log of the host of dataDir holds text.
func hostLogged(dataDir, text string) bool {
	logs, err := filepath.Glob(filepath.Join(dataDir, "logs", "host-*.log"))
	if err != nil {
		return false
	}
	for _, name := range logs {
		raw, err := os.ReadFile(filepath.Clean(name))
		if err == nil && strings.Contains(string(raw), text) {
			return true
		}
	}
	return false
}

// publishedPID is the process id the vendor published in the file name.
func publishedPID(t *testing.T, s scratch, name string) int {
	t.Helper()
	var pid int
	testutil.Poll(t, "the vendor to run", func() bool {
		raw, err := os.ReadFile(filepath.Clean(filepath.Join(filepath.Dir(s.dataDir), name)))
		if err != nil {
			return false
		}
		line, whole := strings.CutSuffix(string(raw), "\n")
		pid, err = strconv.Atoi(line)
		return whole && err == nil
	})
	if err := syscall.Kill(pid, 0); err != nil {
		t.Fatalf("the process of %s does not run: %v", name, err)
	}
	return pid
}

// requireStoredAsHostStop reads the one session as the Go host would.
func requireStoredAsHostStop(t *testing.T, dataDir string) {
	t.Helper()
	store, done := goVendor(t, dataDir)
	defer done()
	sessions, _, err := store.SessionList(t.Context())
	if err != nil || len(sessions) != 1 {
		t.Fatalf("SessionList: %d sessions, %v", len(sessions), err)
	}
	if got := sessions[0]; got.State != "closed" || got.CloseReason != "host_stop" {
		t.Errorf("the session is stored %s %s", got.State, got.CloseReason)
	}
}

func TestRustContractHostStopLeavesNoVendorProcess(t *testing.T) {
	t.Parallel()
	for name, signals := range map[string]int{"one signal": 1, "a second signal": 2} {
		t.Run(name+"/a running turn", func(t *testing.T) {
			t.Parallel()
			p, s, vendors := vendorHost(t, flagStubborn)
			started, err := vendors.StartSession(t.Context(), connect.NewRequest(
				startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace)))
			if err != nil {
				t.Fatalf("start: %v", err)
			}
			send := &vendorsv1.SendRequest{CommandId: "send-1", SessionId: started.Msg.GetSession().GetSessionId(), Text: contractHold}
			if _, err := vendors.Send(t.Context(), connect.NewRequest(send)); err != nil {
				t.Fatalf("send: %v", err)
			}
			stopAndRequireGone(t, p, s, signals)
			if signals == 1 {
				requireStoredAsHostStop(t, s.dataDir)
			}
		})
		t.Run(name+"/a start that has not answered", func(t *testing.T) {
			t.Parallel()
			p, s, vendors := vendorHost(t, flagStubbornStart)
			ctx, cancel := context.WithTimeout(t.Context(), testutil.HangTimeout)
			defer cancel()
			refused := make(chan error, 1)
			supervise.Go(ctx, "test.start-in-flight", func(ctx context.Context) error {
				_, err := vendors.StartSession(ctx, connect.NewRequest(
					startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace)))
				refused <- err
				return nil
			})
			stopAndRequireGone(t, p, s, signals)
			if err := <-refused; err == nil {
				t.Error("the start of a stopped host succeeded")
			}
		})
	}
}
