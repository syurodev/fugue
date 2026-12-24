//go:build unix

package process

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strconv"
	"syscall"
	"testing"
	"testing/fstest"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/supervise"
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
		{name: "token is not a token", token: "garbage", setup: processIs("S", 500), want: unproved},
		{name: "token without a start time", token: vanishedBoot, setup: processIs("S", 500), want: unproved},
		{name: "token with a padded number", token: vanishedBoot + ":0500", setup: processIs("S", 500), want: unproved},
		{name: "token with a trailing space", token: sameBoot + " ", setup: processIs("S", 500), want: unproved},
		{name: "token with a padded boot id", token: " " + sameBoot, setup: processIs("S", 500), want: unproved},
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

// An unfinished read of the recorded process is not a mismatch: the app takes a
// mismatch for a process that is gone.
func TestReapWithoutScopeCannotReadTheProcess(t *testing.T) {
	t.Parallel()
	for name, setup := range map[string]func(*testing.T, vanishedRoots){"stat": unreadableStat, "boot id": noBootID} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			_, procRoot := setupTempCgroupAndProc(t)
			setup(t, vanishedRoots{proc: procRoot})
			proof, err := Reap(context.Background(), Identity{PID: vanishedPID, StartToken: formatLinuxStartToken(vanishedBoot, 500)},
				&ReapOptions{Clock: clock.NewFake(testEpoch()), ProcRoot: procRoot, CgroupRoot: procRoot})
			if !errors.Is(err, errProcUnreadable) || errors.Is(err, ErrIdentityMismatch) {
				t.Fatalf("error = %v, want unreadable and not a mismatch", err)
			}
			if diff := cmp.Diff(StopProof{Status: StopProofUnknown, Reason: ReasonProcessUnreadable}, proof); diff != "" {
				t.Fatalf("proof mismatch (-want +got):\n%s", diff)
			}
		})
	}
}

// nestedScope is a scope whose only process sits in a child cgroup, as
// cgroup.events and the two cgroup.procs files then read.
func nestedScope(t *testing.T, dir string) {
	t.Helper()
	child := filepath.Join(dir, "nested")
	if err := os.MkdirAll(child, 0o700); err != nil {
		t.Fatal(err)
	}
	const members = "cgroup.procs"
	for _, f := range []struct{ dir, name, content string }{
		{dir, "cgroup.events", "populated 1\nfrozen 0\n"},
		{dir, members, ""},
		{child, members, strconv.Itoa(vanishedPID) + "\n"},
	} {
		if err := writeRootFile(f.dir, f.name, []byte(f.content)); err != nil {
			t.Fatal(err)
		}
	}
}

func TestAScopeSeesNestedCgroups(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	nestedScope(t, dir)
	procRoot := t.TempDir()
	writeProcCgroup(t, procRoot, vanishedPID, vanishedUnit+"/nested")
	proc := &Process{scope: &cgroupScope{unitName: vanishedUnit, dirPath: dir, procRoot: procRoot, rel: vanishedUnit}}
	if proc.scope.isEmpty() {
		t.Fatal("a scope with a nested process read as empty")
	}
	if owns, err := proc.OwnsPID(vanishedPID); err != nil || !owns {
		t.Fatalf("OwnsPID of a nested process = %v, %v", owns, err)
	}
	if empty, err := proc.TreeEmpty(); err != nil || empty {
		t.Fatalf("TreeEmpty with a nested process = %v, %v", empty, err)
	}
	// Without cgroup.events the members decide, the nested ones included.
	remove(t, filepath.Join(dir, "cgroup.events"))
	if proc.scope.isEmpty() {
		t.Fatal("a scope with a nested process read as empty without cgroup.events")
	}
}

func TestReapKillsAScopeWhoseProcessIsNested(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	clk := clock.NewFake(testEpoch())
	cgRoot, procRoot := setupTempCgroupAndProc(t)
	dir := filepath.Join(cgRoot, filepath.FromSlash(fakeUserManagerRel()), "app.slice", vanishedUnit)
	nestedScope(t, dir)
	if err := writeRootFile(dir, "cgroup.kill", []byte("0")); err != nil {
		t.Fatal(err)
	}
	done := make(chan struct{})
	var proof StopProof
	var err error
	_ = supervise.Go(ctx, "test.reap_nested", func(ctx context.Context) error {
		proof, err = Reap(ctx, Identity{PID: vanishedPID, StartToken: formatLinuxStartToken(vanishedBoot, 500), ScopeUnit: vanishedUnit},
			&ReapOptions{Clock: clk, CgroupRoot: cgRoot, ProcRoot: procRoot})
		close(done)
		return nil
	})
	driveClockUntil(t, clk, done)
	// The fake scope never empties, so the kill is all there is to see.
	if diff := cmp.Diff(StopProof{Status: StopProofUnknown, Reason: ReasonGroupNotEmpty}, proof); diff != "" || err != nil {
		t.Fatalf("proof mismatch (-want +got), err %v:\n%s", err, diff)
	}
	if killed, err := readRootFile(dir, "cgroup.kill"); err != nil || string(killed) != "1" {
		t.Fatalf("cgroup.kill = %q, %v; want it written", killed, err)
	}
}

type vanishingTree struct {
	fstest.MapFS
	gone string
	err  error
}

func (v vanishingTree) ReadDir(name string) ([]fs.DirEntry, error) {
	if name == v.gone {
		return nil, &fs.PathError{Op: "readdir", Path: name, Err: v.err}
	}
	entries, err := v.MapFS.ReadDir(name)
	if err != nil {
		return nil, fmt.Errorf("list the fake tree: %w", err)
	}
	return entries, nil
}

func TestScopeSearchReadErrors(t *testing.T) {
	t.Parallel()
	tree := fstest.MapFS{"a.slice/" + vanishedUnit + "/cgroup.procs": {}, "b.slice/cgroup.procs": {}}
	found := []string{"a.slice/" + vanishedUnit}
	for _, tc := range []struct {
		name     string
		tree     fs.FS
		complete bool
	}{
		{name: "a child that vanished", tree: vanishingTree{MapFS: tree, gone: "b.slice", err: fs.ErrNotExist}, complete: true},
		{name: "a child that cannot be read", tree: vanishingTree{MapFS: tree, gone: "b.slice", err: fs.ErrPermission}},
	} {
		matches, err := collectScopeMatches(tc.tree, vanishedUnit)
		if diff := cmp.Diff(found, matches); diff != "" || (err == nil) != tc.complete {
			t.Fatalf("%s: complete = %v, err %v, matches (-want +got):\n%s", tc.name, err == nil, err, diff)
		}
	}
	if matches, err := collectScopeMatches(os.DirFS(filepath.Join(t.TempDir(), "gone")), vanishedUnit); err == nil {
		t.Fatalf("a missing root read as a complete search: %v", matches)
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
