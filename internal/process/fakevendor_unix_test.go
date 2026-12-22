//go:build unix

package process

import (
	"bufio"
	"context"
	"fmt"
	"io"
	"maps"
	"os"
	"os/exec"
	"os/signal"
	"strconv"
	"syscall"

	"github.com/syurodev/fugue/internal/testutil"
)

const (
	fakeVendorModeHoldPipes        = "hold-pipes"
	fakeVendorModeSetsidGrandchild = "setsid-grandchild"
	fakeVendorModeLateDaemon       = "late-daemon"
	fakeVendorModeEscaped          = "escaped-grandchild"
	// escapedStdoutOnly leaves the escaped process stdout only, so that stderr
	// reaches EOF when the leader dies.
	escapedStdoutOnly = "stdout-only"
)

func isFakeSystemdRunInvocation() bool {
	return len(os.Args) > 2 && os.Args[1] == "--user" && os.Args[2] == "--scope"
}

func unixModes() map[string]func() {
	if !isFakeSystemdRunInvocation() {
		maybeWriteStandaloneFakeProcStat()
	}
	modes := map[string]func(){
		fakeVendorModeSetsidGrandchild: runSetsidGrandchild,
		fakeVendorModeEscaped:          runEscaped,
		"escaped-intermediate":         runEscapedIntermediate,
		"fake-systemd-run":             runFakeSystemdRun,
		fakeVendorModeHoldPipes:        runHoldPipes,
		fakeVendorModeLateDaemon:       runLateDaemon,
		"late-intermediate":            runLateIntermediate,
	}
	maps.Copy(modes, platformModes())
	return modes
}

// blockForever parks the fake vendor until a signal with a default action
// kills it. A bare `select {}` would not do: with no other goroutine the Go
// runtime aborts it as a deadlock; a registered signal keeps it alive.
func blockForever() {
	sigCh := make(chan os.Signal, 1)
	signal.Notify(sigCh, syscall.SIGUSR1)
	for {
		<-sigCh
	}
}

// runSetsidGrandchild starts a grandchild in its own session (the Codex
// orphan from the spike). It inherits stdout and stderr, so it holds the
// write ends after the group is killed.
func runSetsidGrandchild() {
	exe, err := os.Executable()
	if err != nil {
		os.Exit(1)
	}
	grandchild := &exec.Cmd{
		Path:        exe,
		Args:        []string{exe, fakeVendorFlag, fakeVendorModeHoldPipes},
		Stdout:      os.Stdout,
		Stderr:      os.Stderr,
		SysProcAttr: &syscall.SysProcAttr{Setsid: true},
	}
	if startErr := grandchild.Start(); startErr != nil {
		os.Exit(1)
	}
	writeQuietly(os.Stdout, fmt.Sprintf("GRANDCHILD %d\n", grandchild.Process.Pid))
	writeQuietly(os.Stdout, "READY\n")
	blockForever()
}

// runEscaped waits for a line on stdin, then starts a grandchild in its own
// session through an intermediate that exits at once. READY follows the
// intermediate's reap.
func runEscaped() {
	if _, err := bufio.NewReader(os.Stdin).ReadString('\n'); err != nil {
		os.Exit(1)
	}
	exe, err := os.Executable()
	if err != nil {
		os.Exit(1)
	}
	intermediate := &exec.Cmd{
		Path:   exe,
		Args:   append([]string{exe, fakeVendorFlag, "escaped-intermediate"}, os.Args[3:]...),
		Stdout: os.Stdout,
		Stderr: os.Stderr,
	}
	if intermediate.Run() != nil {
		os.Exit(1)
	}
	writeQuietly(os.Stdout, "READY\n")
	blockForever()
}

func runEscapedIntermediate() {
	exe, err := os.Executable()
	if err != nil {
		os.Exit(1)
	}
	grandchild := &exec.Cmd{
		Path:        exe,
		Args:        []string{exe, fakeVendorFlag, fakeVendorModeHoldPipes},
		Stdout:      os.Stdout,
		Stderr:      os.Stderr,
		SysProcAttr: &syscall.SysProcAttr{Setsid: true},
	}
	if os.Args[len(os.Args)-1] == escapedStdoutOnly {
		grandchild.Stderr = nil
	}
	if grandchild.Start() != nil {
		os.Exit(1)
	}
	writeQuietly(os.Stdout, fmt.Sprintf("GRANDCHILD %d\n", grandchild.Process.Pid))
}

// runLateDaemon waits for a line on stdin before it forks, so the fork happens
// after the spawn has returned. It then starts an intermediate that starts a
// daemon in its own session, reports both, says when the intermediate has been
// reaped (the daemon is re-parented by then) and exits on stdin EOF.
func runLateDaemon() {
	writeQuietly(os.Stdout, "READY\n")
	in := bufio.NewReader(os.Stdin)
	if _, err := in.ReadString('\n'); err != nil {
		os.Exit(1)
	}
	exe, err := os.Executable()
	if err != nil {
		os.Exit(1)
	}
	intermediate := &exec.Cmd{Path: exe, Args: []string{exe, fakeVendorFlag, "late-intermediate"}}
	out, err := intermediate.StdoutPipe()
	if err != nil || intermediate.Start() != nil {
		os.Exit(1)
	}
	daemon, err := bufio.NewReader(out).ReadString('\n')
	if err != nil {
		os.Exit(1)
	}
	writeQuietly(os.Stdout, fmt.Sprintf("INTERMEDIATE %d\n", intermediate.Process.Pid))
	writeQuietly(os.Stdout, daemon)
	// The test kills the intermediate, so Wait reports that signal.
	if err := intermediate.Wait(); err != nil {
		writeQuietly(os.Stdout, "REAPED\n")
	}
	if _, err := io.Copy(io.Discard, in); err != nil {
		os.Exit(1)
	}
}

func runLateIntermediate() {
	exe, err := os.Executable()
	if err != nil {
		os.Exit(1)
	}
	daemon := &exec.Cmd{
		Path:        exe,
		Args:        []string{exe, fakeVendorFlag, fakeVendorModeHoldPipes},
		SysProcAttr: &syscall.SysProcAttr{Setsid: true},
	}
	if daemon.Start() != nil {
		os.Exit(1)
	}
	writeQuietly(os.Stdout, fmt.Sprintf("DAEMON %d\n", daemon.Process.Pid))
	blockForever()
}

func runHoldPipes() {
	blockForever()
}

func maybeWriteStandaloneFakeProcStat() {
	var procRoot, skipStat string
	for _, entry := range os.Environ() {
		if v, ok := cutPrefix(entry, "FUGUE_TEST_PROC_ROOT="); ok {
			procRoot = v
		} else if v, ok := cutPrefix(entry, "FUGUE_TEST_SKIP_PROC_STAT="); ok {
			skipStat = v
		}
	}
	if procRoot == "" || skipStat == "1" {
		return
	}
	pid := os.Getpid()
	if !writeFakeProcStatOnly(procRoot, pid) {
		os.Exit(1)
	}
}

// runFakeSystemdRun emulates systemd-run --user --scope --unit=<name> -- <argv...>
// by verifying XDG_RUNTIME_DIR is present in its environment, starting in the
// parent's cgroup, moving into the scope under the current user's
// user@<uid>.service subtree, and then executing the target fake vendor mode.
func runFakeSystemdRun() {
	if !hasFakeXDGRuntimeDir() {
		os.Exit(1)
	}
	unitName, targetArgv := parseSystemdRunInvocation()
	if len(targetArgv) == 0 {
		os.Exit(2)
	}
	if len(targetArgv) == 1 && targetArgv[0] == "true" {
		os.Exit(0)
	}
	if refuseExistingUnit(unitName) {
		os.Exit(1)
	}
	setupFakeSystemdFiles(unitName)
	for i, arg := range targetArgv {
		if arg == fakeVendorFlag && i+1 < len(targetArgv) {
			runFakeVendor(targetArgv[i+1])
			return
		}
	}
	os.Exit(2)
}

// parseSystemdRunInvocation splits os.Args into the --unit name and the argv
// after the -- separator.
func parseSystemdRunInvocation() (string, []string) {
	unitName := ""
	separator := -1
	for i, arg := range os.Args {
		if arg == "--" {
			separator = i
			break
		}
		if v, ok := cutPrefix(arg, "--unit="); ok {
			unitName = v
		}
	}
	if separator < 0 {
		return unitName, nil
	}
	return unitName, os.Args[separator+1:]
}

func cutPrefix(s, prefix string) (string, bool) {
	if len(s) >= len(prefix) && s[:len(prefix)] == prefix {
		return s[len(prefix):], true
	}
	return "", false
}

func hasFakeXDGRuntimeDir() bool {
	for _, entry := range os.Environ() {
		if v, ok := cutPrefix(entry, "XDG_RUNTIME_DIR="); ok && v != "" {
			return true
		}
	}
	return false
}

func fakeUserManagerRel() string {
	uid := os.Getuid()
	return fmt.Sprintf("user.slice/user-%d.slice/user@%d.service", uid, uid)
}

func readFakeSystemdEnv() (cgRoot, procRoot, procCgOverride string) {
	for _, entry := range os.Environ() {
		if v, ok := cutPrefix(entry, "FUGUE_TEST_CGROUP_ROOT="); ok {
			cgRoot = v
		} else if v, ok := cutPrefix(entry, "FUGUE_TEST_PROC_ROOT="); ok {
			procRoot = v
		} else if v, ok := cutPrefix(entry, "FUGUE_TEST_PROC_CGROUP_OVERRIDE="); ok {
			procCgOverride = v
		}
	}
	return cgRoot, procRoot, procCgOverride
}

// refuseExistingUnit emulates systemd-run refusing a unit that already exists:
// with FUGUE_TEST_REFUSE_EXISTING_UNIT=1 the launcher exits before it touches
// anything when the unit's cgroup directory is present, which is how a real
// systemd-run refuses a respawn while the old scope still has processes.
func refuseExistingUnit(unitName string) bool {
	if unitName == "" {
		return false
	}
	refuse := false
	for _, entry := range os.Environ() {
		if v, ok := cutPrefix(entry, "FUGUE_TEST_REFUSE_EXISTING_UNIT="); ok && v == "1" {
			refuse = true
		}
	}
	if !refuse {
		return false
	}
	cgRoot, _, _ := readFakeSystemdEnv()
	if cgRoot == "" {
		return false
	}
	root, err := os.OpenRoot(cgRoot)
	if err != nil {
		return false
	}
	defer closeQuietly(root)
	_, statErr := root.Stat(fakeUserManagerRel() + "/app.slice/" + unitName)
	return statErr == nil
}

func setupFakeSystemdFiles(unitName string) {
	if unitName == "" {
		return
	}
	cgRoot, procRoot, procCgOverride := readFakeSystemdEnv()
	pid := os.Getpid()
	if procRoot != "" {
		stageParentCgroup(procRoot, pid)
	}
	if cgRoot != "" && !writeFakeCgroupUnit(cgRoot, unitName, pid) {
		os.Exit(1)
	}
	if procRoot != "" {
		stageMovedScopeCgroup(procRoot, unitName, procCgOverride, pid)
	}
}

func stageParentCgroup(procRoot string, pid int) {
	parentCg := "0::/" + fakeUserManagerRel() + "/init.scope"
	if !writeFakeProcStatAndCgroup(procRoot, parentCg, pid) {
		os.Exit(1)
	}
	waitFakeScopeMoveGate(procRoot)
}

func stageMovedScopeCgroup(procRoot, unitName, procCgOverride string, pid int) {
	scopeCg := "0::/" + fakeUserManagerRel() + "/app.slice/" + unitName
	if procCgOverride != "" {
		scopeCg = procCgOverride
	}
	if !writeFakeProcCgroup(procRoot, scopeCg, pid) {
		os.Exit(1)
	}
	if err := writeRootFile(procRoot, "stage-scope-moved", []byte("1")); err != nil {
		os.Exit(1)
	}
}

func waitFakeScopeMoveGate(procRoot string) {
	if err := writeRootFile(procRoot, "stage-parent-ready", []byte("1")); err != nil {
		os.Exit(1)
	}
	if _, err := readRootFile(procRoot, "wait-for-poll"); err != nil {
		return
	}
	err := testutil.WaitFor(context.Background(), "allow-scope-move", func() bool {
		_, err := readRootFile(procRoot, "allow-scope-move")
		return err == nil
	})
	if err != nil {
		os.Exit(1)
	}
}

func writeFakeCgroupUnit(cgRoot, unitName string, pid int) bool {
	root, err := os.OpenRoot(cgRoot)
	if err != nil {
		return false
	}
	defer closeQuietly(root)
	relDir := fakeUserManagerRel() + "/app.slice/" + unitName
	if err := root.MkdirAll(relDir, 0o700); err != nil {
		return false
	}
	if err := root.WriteFile(relDir+"/cgroup.procs", []byte(fmt.Sprintf("%d\n", pid)), 0o600); err != nil {
		return false
	}
	return root.WriteFile(relDir+"/cgroup.events", []byte("populated 1\nfrozen 0\n"), 0o600) == nil
}

func writeFakeProcStatOnly(procRoot string, pid int) bool {
	root, err := os.OpenRoot(procRoot)
	if err != nil {
		return false
	}
	defer closeQuietly(root)
	pidRel := strconv.Itoa(pid)
	if err := root.MkdirAll(pidRel, 0o700); err != nil {
		return false
	}
	statLine := fmt.Sprintf("%d (vendor) S 1 %d %d 0 -1 4194304 100 0 0 0 1 1 0 0 20 0 1 0 98765 1000 100 18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0\n", pid, pid, pid)
	if err := root.WriteFile(pidRel+"/stat.tmp", []byte(statLine), 0o600); err != nil {
		return false
	}
	if err := root.Rename(pidRel+"/stat.tmp", pidRel+"/stat"); err != nil {
		return false
	}
	return root.WriteFile("stat-ready", []byte("1"), 0o600) == nil
}

func writeFakeProcStatAndCgroup(procRoot, cgLine string, pid int) bool {
	if !writeFakeProcStatOnly(procRoot, pid) {
		return false
	}
	return writeFakeProcCgroup(procRoot, cgLine, pid)
}

func writeFakeProcCgroup(procRoot, cgLine string, pid int) bool {
	root, err := os.OpenRoot(procRoot)
	if err != nil {
		return false
	}
	defer closeQuietly(root)
	pidRel := strconv.Itoa(pid)
	if err := root.WriteFile(pidRel+"/cgroup.tmp", []byte(cgLine+"\n"), 0o600); err != nil {
		return false
	}
	return root.Rename(pidRel+"/cgroup.tmp", pidRel+"/cgroup") == nil
}
