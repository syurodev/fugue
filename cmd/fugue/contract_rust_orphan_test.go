//go:build unix

package main

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"strconv"

	"github.com/syurodev/fugue/internal/testutil"
)

// The scripted vendor's side of `( setsid program & )` (FUG-655): a shell starts
// the orphan in a session of its own and ends at once, so that nothing links the
// orphan to the vendor any more. A shell, because a test binary takes long enough
// to end that the host's sweep would see the orphan under it.

const (
	contractDetaches  = "contract detach"
	contractOrphanArg = "contract-orphan"
	// contractDetachOwnArg runs the test binary as a gh that leaves a program
	// running, and names the file for its number.
	contractDetachOwnArg = "contract-detach-own"
	// flagBare has the orphan run without the environment of its vendor.
	flagBare      = "contract-bare-flag"
	orphanPIDFile = "contract-orphan-pid"
	orphanHello   = "contract-orphan-hello"
	// orphanScript runs the test binary, its $0, as the orphan of this shell.
	orphanScript = `/usr/bin/setsid "$0" ` + contractOrphanArg + ` $$ </dev/null >/dev/null 2>&1 &`
)

// detachFromVendor detaches the orphan and waits until it knocked.
func detachFromVendor() {
	if err := runDetach(); err != nil {
		os.Exit(1)
	}
}

func runDetach() error {
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	defer cancel()
	exe, err := os.Executable()
	if err != nil {
		return fmt.Errorf("find the test binary: %w", err)
	}
	shell := exec.CommandContext(ctx, "/bin/sh")
	shell.Args = append(shell.Args, "-c", orphanScript, exe)
	if flagged(flagBare) {
		shell.Env = []string{}
	}
	if err := shell.Run(); err != nil {
		return fmt.Errorf("run the shell: %w", err)
	}
	if err := testutil.WaitFor(ctx, "the orphan's hello", func() bool { return flagged(orphanHello) }); err != nil {
		return fmt.Errorf("await the orphan: %w", err)
	}
	return nil
}

// contractOrphan is the orphan. It ends by itself, so that a failed test leaves
// nothing behind.
func contractOrphan(parent string) {
	if err := knockWhenHandedOn(parent); err != nil {
		os.Exit(1)
	}
	linger, stop := context.WithTimeout(context.Background(), 2*testutil.HangTimeout)
	defer stop()
	<-linger.Done()
}

// knockWhenHandedOn waits until the parent is gone, then knocks as a client would.
func knockWhenHandedOn(parent string) error {
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	defer cancel()
	handedOn := func() bool { return strconv.Itoa(os.Getppid()) != parent }
	if err := testutil.WaitFor(ctx, "the parent to end", handedOn); err != nil {
		return fmt.Errorf("await the parent: %w", err)
	}
	publish(orphanPIDFile, strconv.Itoa(os.Getpid()))
	knock, err := knockHere()
	if err != nil {
		return err
	}
	publish(orphanHello, knock)
	return nil
}
