package main

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/pkg/client"
)

// The two hosts of the contract suite (FUG-615), each a real process on its
// own scratch directories. Nothing of the test's environment reaches them: no
// home, no vendor CLI on PATH, no configuration. The Go host is the production
// stack of crashServeArg, whose vendor binary is this test binary.

// goHostVersion is the version serveCrashSubprocess serves.
const goHostVersion = "test-crash"

// scratch is what one host runs on: its data directory and its environment.
type scratch struct {
	dataDir, runtimeDir string
	env                 []string
}

// deepDataDir moves the data directory so deep that its socket path does not
// fit sun_path.
func (s *scratch) deepDataDir(t *testing.T) {
	t.Helper()
	deep := filepath.Join(filepath.Dir(s.dataDir), strings.Repeat("d", 100))
	if err := os.Rename(s.dataDir, deep); err != nil {
		t.Fatalf("move the data directory: %v", err)
	}
	s.dataDir = deep
	s.setEnv(config.EnvDataDir, deep)
}

// fugueHome is the Fugue home newScratch made next to the data directory.
func (s *scratch) fugueHome() string { return filepath.Join(filepath.Dir(s.dataDir), "f") }

func (s *scratch) setEnv(name, value string) {
	s.env = append(slices.DeleteFunc(s.env, func(entry string) bool {
		return strings.HasPrefix(entry, name+"=")
	}), name+"="+value)
}

// newScratch lays out the directories of one host. The data directory starts
// as a migrated database, the same for both hosts; hostConfig, if any, is the
// config.toml of the scratch Fugue home.
func newScratch(t *testing.T, kind, hostConfig string) scratch {
	t.Helper()
	root := shortTempDir(t, "fg-"+kind)
	dir := func(name string) string {
		path := filepath.Join(root, name)
		if err := os.Mkdir(path, 0o700); err != nil {
			t.Fatalf("mkdir: %v", err)
		}
		return path
	}
	s := scratch{dataDir: dir("d"), runtimeDir: dir("r")}
	if err := os.CopyFS(s.dataDir, os.DirFS(templateDir(os.Getpid()))); err != nil {
		t.Fatalf("seed the data directory: %v", err)
	}
	fugueHome := dir("f")
	if hostConfig != "" {
		if err := os.WriteFile(filepath.Join(fugueHome, "config.toml"), []byte(hostConfig), 0o600); err != nil {
			t.Fatalf("write config.toml: %v", err)
		}
	}
	s.env = []string{
		config.EnvDataDir + "=" + s.dataDir,
		config.EnvFugueHome + "=" + fugueHome,
		config.EnvRuntimeDir + "=" + s.runtimeDir,
		"HOME=" + dir("h"),
		"XDG_CONFIG_HOME=" + dir("c"),
		"TMPDIR=" + dir("t"),
		// An empty directory: no vendor CLI, gh or systemd tool is found.
		"PATH=" + dir("b"),
	}
	return s
}

// hostBinary is the executable of a host and its arguments.
func hostBinary(t *testing.T, kind string) (string, []string) {
	t.Helper()
	if kind == probeRustHost {
		return coreBinary(t, "fugue-hostd"), []string{testServe}
	}
	exe, err := os.Executable()
	if err != nil {
		t.Fatalf("executable: %v", err)
	}
	return exe, []string{crashServeArg}
}

// hostVersion is the version the host of kind reports.
func hostVersion(t *testing.T, kind string) string {
	t.Helper()
	if kind == probeGoHost {
		return goHostVersion
	}
	var out testutil.SyncBuffer
	cmd := procCommand(t, coreBinary(t, "fugue-hostd"), "--version")
	cmd.Stdout = &out
	if err := startProc(t, cmd).wait(t); err != nil {
		t.Fatalf("fugue-hostd --version: %v", err)
	}
	return strings.TrimPrefix(strings.TrimSpace(out.String()), "fugue-hostd ")
}

// spawnHost starts the host of kind on s without waiting for it to serve.
func spawnHost(t *testing.T, kind string, s scratch) *proc {
	t.Helper()
	bin, args := hostBinary(t, kind)
	cmd := procCommand(t, bin, args...)
	cmd.Env = s.env
	return startProc(t, cmd)
}

// awaitServing waits until the host has published its host.json.
func awaitServing(t *testing.T, p *proc, dataDir string) client.HostFile {
	t.Helper()
	var hf client.HostFile
	testutil.Poll(t, "host.json", func() bool {
		if !p.running() {
			t.Fatalf("the host ended before it served: %v: %s", p.err, p.stderr.String())
		}
		var err error
		hf, err = client.ReadTrustedHostFile(dataDir)
		return err == nil
	})
	return hf
}

// exitCodeOf reads a Wait result.
func exitCodeOf(t *testing.T, p *proc) int {
	t.Helper()
	return contractExitCode(t, p.wait(t))
}

// stop ends a host that is not already ending by itself, and requires a clean
// exit.
func (h *contractHost) stop() {
	h.t.Helper()
	if h.ended {
		return
	}
	if !h.stopping {
		h.signal(syscall.SIGTERM)
	}
	if code := exitCodeOf(h.t, h.proc); code != exitOK {
		h.t.Errorf("the %s host exited %d: %s", h.kind, code, h.proc.stderr.String())
	}
}

// signal sends sig to the host this suite spawned.
func (h *contractHost) signal(sig syscall.Signal) {
	h.t.Helper()
	if err := h.proc.cmd.Process.Signal(sig); err != nil {
		h.t.Fatalf("signal the %s host: %v", h.kind, err)
	}
}
