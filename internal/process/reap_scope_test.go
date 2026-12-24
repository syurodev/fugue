//go:build unix

package process

import (
	"context"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strconv"
	"syscall"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/clock"
)

const (
	vanishedPID  = 4242
	vanishedUnit = "fugue-vendor-vanished.scope"
	vanishedBoot = "boot-uuid-1234" // what setupTempCgroupAndProc writes
)

type vanishedRoots struct{ cgroup, proc, userMgr string }

func (r vanishedRoots) stat(t *testing.T, state string, startTime uint64) {
	t.Helper()
	dir := filepath.Join(r.proc, strconv.Itoa(vanishedPID))
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	line := strconv.Itoa(vanishedPID) + " (vendor) " + state + " 1 4242 4242 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 " +
		strconv.FormatUint(startTime, 10) + " 0\n"
	if err := writeRootFile(dir, "stat", []byte(line)); err != nil {
		t.Fatal(err)
	}
}

func (r vanishedRoots) mkdir(t *testing.T, rel string) string {
	t.Helper()
	dir := filepath.Join(r.userMgr, filepath.FromSlash(rel))
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	return dir
}

func remove(t *testing.T, path string) {
	t.Helper()
	if err := os.RemoveAll(path); err != nil {
		t.Fatal(err)
	}
}

func removeScope(t *testing.T, unitDir string) {
	t.Helper()
	remove(t, unitDir)
}

// unreadableDir leaves an empty directory nobody can list; being empty, the
// temp directory can still be removed.
func unreadableDir(t *testing.T, r vanishedRoots) {
	t.Helper()
	if err := os.Chmod(r.mkdir(t, "locked.slice"), 0); err != nil {
		t.Fatal(err)
	}
}

func processIs(state string, startTime uint64) func(*testing.T, vanishedRoots) {
	return func(t *testing.T, r vanishedRoots) {
		t.Helper()
		r.stat(t, state, startTime)
	}
}

func unreadableStat(t *testing.T, r vanishedRoots) {
	t.Helper()
	// A directory in place of the file fails the read without saying the
	// process is gone.
	if err := os.MkdirAll(filepath.Join(r.proc, strconv.Itoa(vanishedPID), "stat"), 0o700); err != nil {
		t.Fatal(err)
	}
}

func twoScopes(t *testing.T, r vanishedRoots) {
	t.Helper()
	r.mkdir(t, "a.slice/"+vanishedUnit)
	r.mkdir(t, "b.slice/"+vanishedUnit)
}

func noUserManager(t *testing.T, r vanishedRoots) {
	t.Helper()
	remove(t, r.userMgr)
}

func noSelfCgroup(t *testing.T, r vanishedRoots) {
	t.Helper()
	remove(t, filepath.Join(r.proc, "self"))
}

func noBootID(t *testing.T, r vanishedRoots) {
	t.Helper()
	remove(t, filepath.Join(r.proc, "sys"))
}

func TestReapVanishedScope(t *testing.T) {
	t.Parallel()
	sameBoot := formatLinuxStartToken(vanishedBoot, 500)
	oldBoot := formatLinuxStartToken("boot-earlier", 500)
	gone := StopProof{Status: StopProofProved, Reason: ReasonScopeRemoved}
	rebooted := StopProof{Status: StopProofProved, Reason: ReasonBootChanged}
	unproved := StopProof{Status: StopProofUnknown, Reason: ReasonScopeUnverified}
	cases := []struct {
		name  string
		token string
		setup func(*testing.T, vanishedRoots)
		want  StopProof
	}{
		{name: "no directory and no process", token: sameBoot, want: gone},
		{name: "pid reused", token: sameBoot, setup: processIs("S", 900), want: gone},
		{name: "only a zombie is left", token: sameBoot, setup: processIs("Z", 500), want: gone},
		{name: "recorded process still lives", token: sameBoot, setup: processIs("S", 500), want: unproved},
		{name: "process cannot be read", token: sameBoot, setup: unreadableStat, want: unproved},
		{name: "no recorded token", token: "", want: unproved},
		{name: "unreadable subtree", token: sameBoot, setup: unreadableDir, want: unproved},
		{name: "no user manager cgroup", token: sameBoot, setup: noUserManager, want: unproved},
		{name: "user manager cgroup unresolvable", token: sameBoot, setup: noSelfCgroup, want: unproved},
		{name: "boot id unreadable", token: oldBoot, setup: noBootID, want: unproved},
		{name: "two directories", token: sameBoot, setup: twoScopes, want: unproved},
		{name: "two directories after a reboot", token: oldBoot, setup: twoScopes, want: unproved},
		{name: "earlier boot", token: oldBoot, want: rebooted},
		{name: "earlier boot with no user manager", token: oldBoot, setup: noUserManager, want: rebooted},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			cgRoot, procRoot := setupTempCgroupAndProc(t)
			roots := vanishedRoots{cgroup: cgRoot, proc: procRoot, userMgr: filepath.Join(cgRoot, filepath.FromSlash(fakeUserManagerRel()))}
			if tc.setup != nil {
				tc.setup(t, roots)
			}
			proof, err := Reap(context.Background(), Identity{PID: vanishedPID, StartToken: tc.token, ScopeUnit: vanishedUnit},
				&ReapOptions{Clock: clock.NewFake(testEpoch()), CgroupRoot: cgRoot, ProcRoot: procRoot})
			if diff := cmp.Diff(tc.want, proof); diff != "" {
				t.Fatalf("proof mismatch (-want +got):\n%s", diff)
			}
			if proved := tc.want.Status == StopProofProved; proved != (err == nil) || !proved && !errors.Is(err, ErrIdentityMismatch) {
				t.Fatalf("error = %v for %+v", err, proof)
			}
		})
	}
}

func TestARemovedCgroupReadsAsEmpty(t *testing.T) {
	t.Parallel()
	scope := &cgroupScope{unitName: vanishedUnit, dirPath: filepath.Join(t.TempDir(), vanishedUnit)}
	if !scope.isEmpty() {
		t.Fatal("a removed scope must read as empty")
	}
	if pids, err := scope.readProcs(); err != nil || len(pids) != 0 {
		t.Fatalf("readProcs of a removed scope = %v, %v", pids, err)
	}
	for _, err := range []error{fs.ErrNotExist, &fs.PathError{Op: "read", Path: "cgroup.procs", Err: syscall.ENODEV}} {
		if !cgroupRemoved(err) {
			t.Fatalf("cgroupRemoved(%v) = false", err)
		}
	}
	if cgroupRemoved(fs.ErrPermission) {
		t.Fatal("a cgroup that cannot be read is not a removed one")
	}
}
