package main

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/hostapi"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/pkg/client"
)

const (
	contractTimeout     = 10 * time.Second
	contractPollEvery   = 25 * time.Millisecond
	contractCmdID       = "contract-shutdown-1"
	contractTopic       = app.TopicInteraction
	contractHostVersion = "0.0.0"
)

var (
	errContractExitTimeout  = errors.New("timed out waiting for fugue-hostd exit")
	errContractDrainTimeout = errors.New("timed out waiting for Go host drain")
)

type contractTarget struct {
	name     string
	dataDir  string
	sockPath string
	waitExit func(t *testing.T) error
}

func TestHostServiceContractParity(t *testing.T) {
	t.Parallel()
	rustBin := buildRustHostd(t)

	for _, tc := range []struct {
		name  string
		start func(t *testing.T) contractTarget
	}{
		{name: "go", start: startContractGoHost},
		{name: "rust", start: func(t *testing.T) contractTarget {
			t.Helper()
			return startContractRustHost(t, rustBin)
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			target := tc.start(t)
			assertContractHelloKinds(t, target.sockPath)
			assertContractVersionMismatch(t, target.sockPath)
			assertContractStatus(t, target.sockPath)
			assertContractSubscribe(t, target.sockPath)
			assertContractHeavySlotContention(t, target.sockPath)
			assertContractShutdownDrain(t, target)
		})
	}
}

func TestRustHostdSecurityAndLock(t *testing.T) {
	t.Parallel()
	rustBin := buildRustHostd(t)
	assertRustRefusesBroadDataDir(t, rustBin)
	assertRustEnforcesSingleInstanceLock(t, rustBin)
}

func contractCloseQuietly(c io.Closer) {
	if c == nil {
		return
	}
	if err := c.Close(); err != nil {
		return
	}
}

func contractDialParams(kind client.Kind, versions []string) client.Params {
	return client.Params{
		Kind:        kind,
		Name:        "contract-test",
		Version:     "0.0.0",
		APIVersions: versions,
	}
}

func assertContractHelloKinds(t *testing.T, sockPath string) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), contractTimeout)
	defer cancel()
	for _, kind := range []client.Kind{client.KindTUI, client.KindCLI, client.KindApp, client.KindAppBackground} {
		cli, err := client.DialTrusted(ctx, sockPath, contractDialParams(kind, []string{"v1"}))
		if err != nil {
			t.Fatalf("DialTrusted(%s): %v", kind, err)
		}
		cli.Close()
	}
}

func assertContractVersionMismatch(t *testing.T, sockPath string) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), contractTimeout)
	defer cancel()
	_, err := client.DialTrusted(ctx, sockPath, contractDialParams(client.KindCLI, []string{"v9"}))
	if err == nil {
		t.Fatal("expected VersionMismatchError for v9, got nil")
	}
	var mismatch *client.VersionMismatchError
	if !errors.As(err, &mismatch) {
		t.Fatalf("expected *client.VersionMismatchError, got %T: %v", err, err)
	}
	if len(mismatch.HostAPIVersions) != 1 || mismatch.HostAPIVersions[0] != "v1" {
		t.Fatalf("HostAPIVersions = %v, want [v1]", mismatch.HostAPIVersions)
	}
}

func assertContractStatus(t *testing.T, sockPath string) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), contractTimeout)
	defer cancel()
	cli, err := client.DialTrusted(ctx, sockPath, contractDialParams(client.KindApp, []string{"v1"}))
	if err != nil {
		t.Fatalf("DialTrusted: %v", err)
	}
	defer cli.Close()

	status, err := cli.HostStatus(ctx)
	if err != nil {
		t.Fatalf("HostStatus: %v", err)
	}
	if status.Incarnation == "" || status.HostVersion == "" {
		t.Fatalf("HostStatus missing fields: %+v", status)
	}
	if len(status.SupportedAPIVersions) != 1 || status.SupportedAPIVersions[0] != "v1" {
		t.Fatalf("SupportedAPIVersions = %v, want [v1]", status.SupportedAPIVersions)
	}
	if status.Clients.App < 1 || status.Clients.Total < 1 {
		t.Fatalf("unexpected client counts: %+v", status.Clients)
	}
}

func assertContractSubscribe(t *testing.T, sockPath string) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), contractTimeout)
	defer cancel()
	cli, err := client.DialTrusted(ctx, sockPath, contractDialParams(client.KindApp, []string{"v1"}))
	if err != nil {
		t.Fatalf("DialTrusted: %v", err)
	}
	defer cli.Close()

	status, err := cli.HostStatus(ctx)
	if err != nil {
		t.Fatalf("HostStatus: %v", err)
	}
	subCtx, subCancel := context.WithCancel(ctx)
	defer subCancel()
	stream, err := cli.Subscribe(subCtx, contractTopic, nil)
	if err != nil {
		t.Fatalf("Subscribe: %v", err)
	}
	defer contractCloseQuietly(stream)
	msg, err := stream.Recv()
	if err != nil {
		t.Fatalf("Subscribe first Recv: %v", err)
	}
	if msg.Snapshot == nil || msg.Snapshot.Incarnation != status.Incarnation {
		t.Fatalf("unexpected first subscribe message: %+v (want snapshot for %s)", msg, status.Incarnation)
	}
}

func assertContractHeavySlotContention(t *testing.T, sockPath string) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), contractTimeout)
	defer cancel()
	c1, err := client.DialTrusted(ctx, sockPath, contractDialParams(client.KindCLI, []string{"v1"}))
	if err != nil {
		t.Fatalf("DialTrusted c1: %v", err)
	}
	defer c1.Close()
	c2, err := client.DialTrusted(ctx, sockPath, contractDialParams(client.KindCLI, []string{"v1"}))
	if err != nil {
		t.Fatalf("DialTrusted c2: %v", err)
	}
	defer c2.Close()

	lease1, err := c1.AcquireHeavySlot(ctx)
	if err != nil {
		t.Fatalf("c1 AcquireHeavySlot: %v", err)
	}
	got2 := make(chan *client.HeavyLease, 1)
	err2 := make(chan error, 1)
	supervise.Go(ctx, "test.contract-heavy-waiter", func(taskCtx context.Context) error {
		l2, lerr := c2.AcquireHeavySlot(taskCtx)
		if lerr != nil {
			err2 <- lerr
			return fmt.Errorf("acquire heavy slot: %w", lerr)
		}
		got2 <- l2
		return nil
	})

	holdCtx, holdCancel := context.WithTimeout(ctx, 150*time.Millisecond)
	defer holdCancel()
	select {
	case l2 := <-got2:
		l2.Release()
		lease1.Release()
		t.Fatal("c2 acquired heavy slot while c1 still held it")
	case lerr := <-err2:
		lease1.Release()
		t.Fatalf("c2 AcquireHeavySlot error: %v", lerr)
	case <-holdCtx.Done():
	}

	lease1.Release()
	select {
	case l2 := <-got2:
		l2.Release()
	case lerr := <-err2:
		t.Fatalf("c2 AcquireHeavySlot after release: %v", lerr)
	case <-ctx.Done():
		t.Fatalf("timed out waiting for c2 heavy slot: %v", ctx.Err())
	}
}

func assertContractShutdownDrain(t *testing.T, target contractTarget) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), contractTimeout)
	defer cancel()
	cli, err := client.DialTrusted(ctx, target.sockPath, contractDialParams(client.KindCLI, []string{"v1"}))
	if err != nil {
		t.Fatalf("DialTrusted: %v", err)
	}
	defer cli.Close()

	stream, err := cli.Subscribe(ctx, contractTopic, nil)
	if err != nil {
		t.Fatalf("Subscribe: %v", err)
	}
	if _, err := stream.Recv(); err != nil {
		contractCloseQuietly(stream)
		t.Fatalf("Subscribe initial Recv: %v", err)
	}
	if err := cli.Shutdown(ctx, contractCmdID); err != nil {
		contractCloseQuietly(stream)
		t.Fatalf("Shutdown: %v", err)
	}
	_, recvErr := stream.Recv()
	contractCloseQuietly(stream)
	if !errors.Is(recvErr, client.ErrStreamEnded) {
		t.Fatalf("open stream after Shutdown returned %v, want ErrStreamEnded", recvErr)
	}
	if target.waitExit != nil {
		if err := target.waitExit(t); err != nil {
			t.Fatalf("host exited with error after Shutdown: %v", err)
		}
	}
}

func shortTempDir(t *testing.T, prefix string) string {
	t.Helper()
	sum := sha256.Sum256([]byte(t.Name()))
	dir := filepath.Join("/tmp", fmt.Sprintf("%s-%d-%s", prefix, os.Getpid(), hex.EncodeToString(sum[:4])))
	if err := os.RemoveAll(dir); err != nil {
		t.Fatalf("reset %s: %v", dir, err)
	}
	if err := syscall.Mkdir(dir, 0o700); err != nil {
		t.Fatalf("Mkdir %s: %v", dir, err)
	}
	t.Cleanup(func() {
		if rmErr := os.RemoveAll(dir); rmErr != nil {
			t.Logf("cleanup %s: %v", dir, rmErr)
		}
	})
	return dir
}

func buildRustHostd(t *testing.T) string {
	t.Helper()
	coreDir := filepath.Clean(filepath.Join("..", "..", "core"))
	cmd := exec.CommandContext(t.Context(), "cargo", "build", "--locked", "-p", "fugue-hostd")
	cmd.Dir = coreDir
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("cargo build fugue-hostd failed: %v\n%s", err, out)
	}
	return filepath.Join(coreDir, "target", "debug", "fugue-hostd")
}

func startContractRustHost(t *testing.T, bin string) contractTarget {
	t.Helper()
	dataDir := shortTempDir(t, "fg-rs")
	ctx, cancel := context.WithCancel(t.Context())
	cmd := exec.CommandContext(ctx, bin)
	cmd.Env = append(os.Environ(), "SYNX_FUGUE_DATA_DIR="+dataDir)
	if err := cmd.Start(); err != nil {
		cancel()
		t.Fatalf("start fugue-hostd: %v", err)
	}
	done := make(chan error, 1)
	supervise.Go(ctx, "test.contract-rust-wait", func(context.Context) error {
		done <- cmd.Wait()
		return nil
	})
	t.Cleanup(func() {
		cancel()
		select {
		case exitErr := <-done:
			if exitErr != nil {
				t.Logf("fugue-hostd cleanup exit: %v", exitErr)
			}
		default:
		}
	})

	hf := waitForHostFile(t, dataDir, done)
	return contractTarget{
		name:     "rust",
		dataDir:  dataDir,
		sockPath: hf.SocketPath,
		waitExit: func(t *testing.T) error {
			t.Helper()
			waitCtx, waitCancel := context.WithTimeout(t.Context(), contractTimeout)
			defer waitCancel()
			select {
			case err := <-done:
				return err
			case <-waitCtx.Done():
				return errContractExitTimeout
			}
		},
	}
}

func waitForHostFile(t *testing.T, dataDir string, done <-chan error) client.HostFile {
	t.Helper()
	waitCtx, waitCancel := context.WithTimeout(t.Context(), contractTimeout)
	defer waitCancel()
	for {
		hf, err := client.ReadTrustedHostFile(dataDir)
		if err == nil {
			return hf
		}
		pollCtx, pollCancel := context.WithTimeout(waitCtx, contractPollEvery)
		select {
		case exitErr := <-done:
			pollCancel()
			t.Fatalf("fugue-hostd exited before writing host.json: %v", exitErr)
		case <-waitCtx.Done():
			pollCancel()
			t.Fatalf("timed out waiting for host.json in %s: %v", dataDir, err)
		case <-pollCtx.Done():
			pollCancel()
		}
	}
}

func assertRustRefusesBroadDataDir(t *testing.T, bin string) {
	t.Helper()
	dataDir := shortTempDir(t, "fg-bad")
	if err := syscall.Chmod(dataDir, 0o755); err != nil {
		t.Fatalf("Chmod 0755: %v", err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), contractTimeout)
	defer cancel()
	cmd := exec.CommandContext(ctx, bin)
	cmd.Env = append(os.Environ(), "SYNX_FUGUE_DATA_DIR="+dataDir)
	if err := cmd.Run(); err == nil {
		t.Fatal("expected fugue-hostd to refuse 0755 data directory")
	}
}

func assertRustEnforcesSingleInstanceLock(t *testing.T, bin string) {
	t.Helper()
	target := startContractRustHost(t, bin)
	ctx, cancel := context.WithTimeout(t.Context(), contractTimeout)
	defer cancel()
	cmd := exec.CommandContext(ctx, bin)
	cmd.Env = append(os.Environ(), "SYNX_FUGUE_DATA_DIR="+target.dataDir)
	if err := cmd.Run(); err == nil {
		t.Fatal("expected second fugue-hostd instance to fail on fugue.lock")
	}
	cli, err := client.DialTrusted(ctx, target.sockPath, contractDialParams(client.KindCLI, []string{"v1"}))
	if err != nil {
		t.Fatalf("DialTrusted: %v", err)
	}
	if err := cli.Shutdown(ctx, contractCmdID); err != nil {
		cli.Close()
		t.Fatalf("Shutdown: %v", err)
	}
	cli.Close()
	if err := target.waitExit(t); err != nil {
		t.Fatalf("first fugue-hostd exited with error: %v", err)
	}
}

type contractGoBackend struct {
	app.Backend
	hub       *app.EventHub
	inc       string
	mu        sync.Mutex
	leases    map[string]app.ClientKind
	heavySlot chan struct{}
	drainCh   chan struct{}
	drainOnce sync.Once
}

func newContractGoBackend() (*contractGoBackend, error) {
	hub := app.NewEventHub("inc-contract-go")
	if err := hub.RegisterEphemeral(contractTopic, func(context.Context) ([]byte, error) {
		return []byte("[]"), nil
	}, 64); err != nil {
		return nil, fmt.Errorf("register contract topic: %w", err)
	}
	return &contractGoBackend{
		hub:       hub,
		inc:       "inc-contract-go",
		leases:    map[string]app.ClientKind{},
		heavySlot: make(chan struct{}, 1),
		drainCh:   make(chan struct{}),
	}, nil
}

func (b *contractGoBackend) Hello(_ context.Context, p app.HelloParams) (app.HelloResult, error) {
	for _, v := range p.SupportedAPIVersions {
		if v == "v1" {
			return app.HelloResult{APIVersion: "v1", HostVersion: contractHostVersion}, nil
		}
	}
	return app.HelloResult{}, errcode.New(errcode.UnsupportedVersion, "unsupported api version")
}

func (b *contractGoBackend) LeaseAcquired(_ context.Context, id string, kind app.ClientKind) error {
	b.mu.Lock()
	b.leases[id] = kind
	b.mu.Unlock()
	return nil
}

func (b *contractGoBackend) LeaseReleased(_ context.Context, id string) {
	b.mu.Lock()
	delete(b.leases, id)
	b.mu.Unlock()
}

func (b *contractGoBackend) Status(_ context.Context) (app.HostStatusView, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	var counts app.ClientCounts
	for _, kind := range b.leases {
		switch kind {
		case app.KindTUI:
			counts.TUI++
		case app.KindCLI:
			counts.CLI++
		case app.KindApp:
			counts.App++
		case app.KindAppBackground:
			counts.AppBackground++
		}
		counts.Total++
	}
	return app.HostStatusView{
		HostVersion:          contractHostVersion,
		SupportedAPIVersions: []string{"v1"},
		Incarnation:          storage.HostIncarnation{IncarnationID: b.inc},
		StartedAt:            time.Unix(1_700_000_000, 0).UTC(),
		Clients:              counts,
	}, nil
}

func (b *contractGoBackend) Shutdown(_ context.Context, _ app.ShutdownCommand) error {
	b.drainOnce.Do(func() { close(b.drainCh) })
	return nil
}

func (b *contractGoBackend) Subscribe(ctx context.Context, p app.SubscribeParams) (*app.Subscription, error) {
	sub, err := b.hub.Subscribe(ctx, p)
	if err != nil {
		return nil, fmt.Errorf("subscribe contract hub: %w", err)
	}
	return sub, nil
}

func (b *contractGoBackend) EndStreams() { b.hub.EndStreams() }

func (b *contractGoBackend) AcquireHeavySlot(ctx context.Context) (func(), <-chan struct{}, error) {
	select {
	case b.heavySlot <- struct{}{}:
		var once sync.Once
		return func() { once.Do(func() { <-b.heavySlot }) }, b.drainCh, nil
	case <-ctx.Done():
		return nil, nil, fmt.Errorf("acquire heavy slot: %w", ctx.Err())
	case <-b.drainCh:
		return nil, nil, errcode.New(errcode.Unavailable, "host shutting down")
	}
}

func startContractGoHost(t *testing.T) contractTarget {
	t.Helper()
	dataDir := shortTempDir(t, "fg-go")
	sock, err := hostapi.ListenSocket(t.Context(), hostapi.SocketOptions{DataDir: dataDir})
	if err != nil {
		t.Fatalf("ListenSocket: %v", err)
	}
	backend, err := newContractGoBackend()
	if err != nil {
		t.Fatalf("newContractGoBackend: %v", err)
	}
	srv := hostapi.NewServer(hostapi.ServerConfig{
		Socket:  sock,
		DataDir: dataDir,
		IDs:     ids.NewUUIDv7(clock.NewFake(time.Unix(0, 0)), ids.NewDeterministic("contract")),
		HostUID: int64(os.Getuid()),
	})
	if err := srv.Start(t.Context(), backend); err != nil {
		t.Fatalf("Server.Start: %v", err)
	}
	drainDone := make(chan struct{})
	var drainErr error
	supervise.Go(t.Context(), "test.contract-go-drain", func(taskCtx context.Context) error {
		defer close(drainDone)
		<-backend.drainCh
		drainErr = srv.Drain(context.WithoutCancel(taskCtx), false)
		return nil
	})
	t.Cleanup(func() {
		if err := backend.Shutdown(context.WithoutCancel(t.Context()), app.ShutdownCommand{ID: contractCmdID}); err != nil {
			t.Logf("go host cleanup shutdown: %v", err)
		}
		<-drainDone
	})
	return contractTarget{
		name:     "go",
		dataDir:  dataDir,
		sockPath: sock.Path,
		waitExit: func(t *testing.T) error {
			t.Helper()
			waitCtx, waitCancel := context.WithTimeout(t.Context(), contractTimeout)
			defer waitCancel()
			select {
			case <-drainDone:
				if drainErr != nil {
					return fmt.Errorf("drain Go host: %w", drainErr)
				}
				return nil
			case <-waitCtx.Done():
				return errContractDrainTimeout
			}
		},
	}
}
