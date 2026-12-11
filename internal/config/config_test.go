package config_test

import (
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"
	"go.uber.org/goleak"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

func TestMain(m *testing.M) {
	goleak.VerifyTestMain(m)
}

var errNoHome = errors.New("neither $XDG_CONFIG_HOME nor $HOME is defined")

// testRuntimeDir and relativeDir are the absolute and relative directory values the runtime and data dir tests reuse.
const (
	testRuntimeDir = "/run/user/1000"
	relativeDir    = "relative/dir"
)

func userDir(dir string) func() (string, error) {
	return func() (string, error) { return dir, nil }
}

func TestLoadDefaults(t *testing.T) {
	t.Parallel()
	base := filepath.Join(string(filepath.Separator), "home", "ana", ".config")
	got, err := config.Load(config.MapEnv{}, userDir(base))
	if err != nil {
		t.Fatal(err)
	}
	want := config.Config{
		DataDir:    filepath.Join(base, "Fugue"),
		LogLevel:   slog.LevelInfo,
		RuntimeDir: filepath.Join(os.TempDir(), fmt.Sprintf("fugue-%d", os.Getuid())),
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("Config mismatch (-want +got):\n%s", diff)
	}
}

func TestLoadReadsRuntimeDirFromEnvironment(t *testing.T) {
	t.Parallel()
	got, err := config.Load(config.MapEnv{config.EnvRuntimeDir: testRuntimeDir}, userDir(t.TempDir()))
	if err != nil {
		t.Fatal(err)
	}
	if got.RuntimeDir != testRuntimeDir {
		t.Fatalf("RuntimeDir = %q, want /run/user/1000", got.RuntimeDir)
	}
}

// TestResolveRuntimeDirMatchesLoad pins that the exported resolver, which
// ReadLocalImage uses to stay out of the runtime directory, answers what Load
// does: the cleaned absolute XDG_RUNTIME_DIR, the per-user temp directory when
// unset, and a typed refusal for a relative value.
func TestResolveRuntimeDirMatchesLoad(t *testing.T) {
	t.Parallel()
	got, err := config.ResolveRuntimeDir(config.MapEnv{config.EnvRuntimeDir: testRuntimeDir + "/"})
	if err != nil || got != testRuntimeDir {
		t.Fatalf("absolute = %q, %v", got, err)
	}
	unset, err := config.ResolveRuntimeDir(config.MapEnv{})
	if want := filepath.Join(os.TempDir(), fmt.Sprintf("fugue-%d", os.Getuid())); err != nil || unset != want {
		t.Fatalf("unset = %q, %v, want %q", unset, err, want)
	}
	if _, err := config.ResolveRuntimeDir(config.MapEnv{config.EnvRuntimeDir: relativeDir}); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("relative error = %v, want invalid_argument", err)
	}
}

func TestLoadFallsBackToPerUserTempRuntimeDir(t *testing.T) {
	t.Parallel()
	got, err := config.Load(config.MapEnv{}, userDir(t.TempDir()))
	if err != nil {
		t.Fatal(err)
	}
	want := filepath.Join(os.TempDir(), fmt.Sprintf("fugue-%d", os.Getuid()))
	if got.RuntimeDir != want {
		t.Fatalf("RuntimeDir = %q, want %q", got.RuntimeDir, want)
	}
}

func TestLoadOverrides(t *testing.T) {
	t.Parallel()
	dir := filepath.Join(string(filepath.Separator), "var", "lib", "fugue")
	env := config.MapEnv{config.EnvDataDir: dir + "/./", config.EnvLogLevel: "DEBUG"}
	got, err := config.Load(env, userDir(t.TempDir()))
	if err != nil {
		t.Fatal(err)
	}
	if got.DataDir != dir || got.LogLevel != slog.LevelDebug {
		t.Fatalf("Config = %+v, want data dir %s and debug level", got, dir)
	}
}

func TestLoadLogLevels(t *testing.T) {
	t.Parallel()
	for in, want := range map[string]slog.Level{"debug": slog.LevelDebug, "info": slog.LevelInfo, "warn": slog.LevelWarn, "Error": slog.LevelError, "": slog.LevelInfo} {
		got, err := config.Load(config.MapEnv{config.EnvLogLevel: in}, userDir(t.TempDir()))
		if err != nil || got.LogLevel != want {
			t.Errorf("level %q: %v, %v; want %v", in, got.LogLevel, err, want)
		}
	}
}

func TestLoadRejectsBadValues(t *testing.T) {
	t.Parallel()
	cases := map[string]struct {
		env      config.MapEnv
		userDir  func() (string, error)
		wantCode errcode.Code
		wantText string
	}{
		"relative data dir":    {config.MapEnv{config.EnvDataDir: relativeDir}, userDir("/x"), errcode.InvalidArgument, "absolute"},
		"relative runtime dir": {config.MapEnv{config.EnvRuntimeDir: relativeDir}, userDir("/x"), errcode.InvalidArgument, "absolute"},
		"unknown level":        {config.MapEnv{config.EnvLogLevel: "chatty"}, userDir("/x"), errcode.InvalidArgument, "debug, info, warn or error"},
		"no user dir":          {config.MapEnv{}, func() (string, error) { return "", errNoHome }, errcode.FailedPrecondition, config.EnvDataDir},
	}
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			_, err := config.Load(c.env, c.userDir)
			if errcode.CodeOf(err) != c.wantCode || err == nil || !strings.Contains(err.Error(), c.wantText) {
				t.Fatalf("Load = %v, want code %s mentioning %q", err, c.wantCode, c.wantText)
			}
		})
	}
	_, err := config.Load(config.MapEnv{}, func() (string, error) { return "", errNoHome })
	if !errors.Is(err, errNoHome) {
		t.Fatalf("the cause must stay reachable, got %v", err)
	}
}

func TestProcessEnv(t *testing.T) {
	t.Parallel()
	var env config.Env = config.ProcessEnv{}
	if _, ok := env.Lookup("PATH"); !ok {
		t.Error("PATH should be set in a test process")
	}
	if v, ok := env.Lookup("SYNX_FUGUE_SURELY_NOT_SET_BY_ANYONE"); ok || v != "" {
		t.Errorf("unset variable reported as set: %q", v)
	}
}

// FromProcess depends on the machine: it either finds a directory or says why not.
func TestFromProcessFindsADataDirectoryOrExplainsWhy(t *testing.T) {
	t.Parallel()
	got, err := config.FromProcess()
	if err != nil {
		if code := errcode.CodeOf(err); code != errcode.FailedPrecondition && code != errcode.InvalidArgument {
			t.Fatalf("FromProcess = %v, want a configuration error", err)
		}
		return
	}
	if !filepath.IsAbs(got.DataDir) {
		t.Fatalf("DataDir %q is not absolute", got.DataDir)
	}
}

func TestLoadReadsCrashPointAndTriggerNoopWhenUnarmed(t *testing.T) {
	t.Parallel()
	got, err := config.Load(config.MapEnv{config.EnvCrashPoint: config.CrashPointVendorTurnActive}, userDir(t.TempDir()))
	if err != nil {
		t.Fatal(err)
	}
	if got.CrashPoint != config.CrashPointVendorTurnActive {
		t.Fatalf("CrashPoint = %q, want %q", got.CrashPoint, config.CrashPointVendorTurnActive)
	}
	// Unarmed or mismatched crash points must be a zero-cost no-op.
	config.TriggerCrashPoint("", config.CrashPointVendorTurnActive)
	config.TriggerCrashPoint(config.CrashPointTeamTaskRunning, config.CrashPointVendorTurnActive)

	var exitedCode int
	config.TriggerCrashPoint(config.CrashPointVendorTurnActive, config.CrashPointVendorTurnActive, func(code int) {
		exitedCode = code
	})
	if exitedCode != config.CrashExitCode {
		t.Fatalf("TriggerCrashPoint exit code = %d, want %d", exitedCode, config.CrashExitCode)
	}
}

func TestTeamTaskCommittedCrashPointIsNamedAndScoped(t *testing.T) {
	t.Parallel()
	got, err := config.Load(config.MapEnv{config.EnvCrashPoint: config.CrashPointTeamTaskCommitted}, userDir(t.TempDir()))
	if err != nil {
		t.Fatal(err)
	}
	if got.CrashPoint != "team_task_committed" {
		t.Fatalf("CrashPoint = %q, want team_task_committed", got.CrashPoint)
	}
	// A different armed point must not fire this one.
	config.TriggerCrashPoint(config.CrashPointTeamMergeAfterFF, config.CrashPointTeamTaskCommitted)

	var exitedCode int
	config.TriggerCrashPoint(got.CrashPoint, config.CrashPointTeamTaskCommitted, func(code int) { exitedCode = code })
	if exitedCode != config.CrashExitCode {
		t.Fatalf("exit code = %d, want %d", exitedCode, config.CrashExitCode)
	}
}

const betaVersion = "0.0.1-beta.1"

func TestLoadForDefaultLogLevelFollowsTheVersion(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name, version, env string
		want               slog.Level
	}{
		{"beta defaults to debug", betaVersion, "", slog.LevelDebug},
		{"v-prefixed beta defaults to debug", "v1.2.3-beta.10", "", slog.LevelDebug},
		{"beta with build metadata", "1.2.3-beta.1+abc", "", slog.LevelDebug},
		{"stable defaults to info", "0.0.1", "", slog.LevelInfo},
		{"dev defaults to info", "dev", "", slog.LevelInfo},
		{"empty version defaults to info", "", "", slog.LevelInfo},
		{"rc defaults to info", "0.0.1-rc.1", "", slog.LevelInfo},
		{"beta lookalike is not beta", "0.0.1-betamax.1", "", slog.LevelInfo},
		{"user value wins on beta", betaVersion, "warn", slog.LevelWarn},
		{"user info wins on beta", betaVersion, "info", slog.LevelInfo},
		{"user debug wins on stable", "0.0.1", "debug", slog.LevelDebug},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			env := config.MapEnv{}
			if tc.env != "" {
				env[config.EnvLogLevel] = tc.env
			}
			got, err := config.LoadFor(tc.version, env, userDir(t.TempDir()))
			if err != nil || got.LogLevel != tc.want {
				t.Fatalf("LoadFor(%q, %q) = %v, %v; want %v", tc.version, tc.env, got.LogLevel, err, tc.want)
			}
		})
	}
}
