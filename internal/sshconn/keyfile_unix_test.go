//go:build unix

package sshconn

import (
	"path/filepath"
	"syscall"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
)

// SSH-11: a FIFO at the key path is refused and never blocks the host.
func TestSSHE10KeyFileFIFODoesNotBlock(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	fifo := filepath.Join(t.TempDir(), "key_fifo")
	if err := syscall.Mkfifo(fifo, 0o600); err != nil {
		t.Fatal(err)
	}
	cfg := e.cfg
	cfg.KeyPath = fifo
	e.cfg = e.save(&cfg)
	done := make(chan TestResult, 1)
	startTask(t, func() { done <- e.testResult() })
	wantFailure(t, testutil.Await(t, done), StepAuth, errcode.SSHKeyFileInvalid)
}

// A FIFO as known_hosts is refused the same way.
func TestKnownHostsFIFODoesNotBlock(t *testing.T) {
	t.Parallel()
	e := newEnv(t)
	mkdirAllT(t, filepath.Dir(e.knownHostsPath()))
	if err := syscall.Mkfifo(e.knownHostsPath(), 0o600); err != nil {
		t.Fatal(err)
	}
	done := make(chan TestResult, 1)
	startTask(t, func() { done <- e.testResult() })
	wantFailure(t, testutil.Await(t, done), StepHostKey, errcode.SSHConnectFailed)
}
