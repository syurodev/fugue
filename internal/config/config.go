package config

import (
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Environment variables, in the SYNX_FUGUE_ namespace, plus the XDG runtime
// standard read for the socket directory.
const (
	EnvDataDir    = "SYNX_FUGUE_DATA_DIR"
	EnvFugueHome  = "SYNX_FUGUE_HOME"
	EnvLogLevel   = "SYNX_FUGUE_LOG_LEVEL"
	EnvCrashPoint = "SYNX_FUGUE_CRASH_POINT"
	EnvRuntimeDir = "XDG_RUNTIME_DIR"

	// CrashExitCode is the exit status used when an armed crash point fires
	// (128 + SIGKILL).
	CrashExitCode = 137

	// Stage A named crash points (verification v0.15 §3.1, A-E06).
	CrashPointVendorTurnActive       = "vendor_turn_active"
	CrashPointTeamTaskRunning        = "team_task_running"
	CrashPointTeamMergeAfterFF       = "team_merge_after_ff"
	CrashPointInteractionCardPending = "interaction_card_pending"
	CrashPointTeamTaskCommitted      = "team_task_committed"

	dataDirName = "Fugue"
)

// Config is everything the host needs to start.
type Config struct {
	// DataDir holds the database, the lock file and the sockets. It is always
	// absolute and clean.
	DataDir string
	// LogLevel is the minimum level written to the log.
	LogLevel slog.Level
	// RuntimeDir is the base for sockets that do not fit the data directory
	// (host-api §3): XDG_RUNTIME_DIR when set, otherwise a per-user directory
	// fugue creates under the OS temp dir.
	RuntimeDir string
	// CrashPoint is the optional named Stage A crash point armed via
	// SYNX_FUGUE_CRASH_POINT. Empty means unarmed (zero-cost no-op).
	CrashPoint string
}

// Env looks up environment variables. Production uses ProcessEnv; tests use MapEnv.
type Env interface {
	Lookup(key string) (string, bool)
}

// ProcessEnv reads the real process environment.
type ProcessEnv struct{}

// Lookup returns the variable's value and whether it is set.
func (ProcessEnv) Lookup(key string) (string, bool) { return os.LookupEnv(key) }

// MapEnv is an in-memory environment.
type MapEnv map[string]string

// Lookup returns the variable's value and whether it is set.
func (m MapEnv) Lookup(key string) (string, bool) {
	v, ok := m[key]
	return v, ok
}

// FromProcess loads the configuration from the process environment and the
// operating system's user configuration directory.
func FromProcess() (Config, error) { return Load(ProcessEnv{}, os.UserConfigDir) }

// FromProcessFor is FromProcess for a host built with the given version: a beta
// build logs at debug unless EnvLogLevel is set (see LoadFor).
func FromProcessFor(version string) (Config, error) {
	return LoadFor(version, ProcessEnv{}, os.UserConfigDir)
}

// Load builds a Config. The data directory defaults to <user config dir>/Fugue.
func Load(env Env, userConfigDir func() (string, error)) (Config, error) {
	return LoadFor("", env, userConfigDir)
}

// LoadFor is Load for a host built with the given version. When the version is
// a beta prerelease (IsBetaVersion) the default log level is debug instead of
// info; a value in EnvLogLevel always wins.
func LoadFor(version string, env Env, userConfigDir func() (string, error)) (Config, error) {
	dir, err := dataDir(env, userConfigDir)
	if err != nil {
		return Config{}, err
	}
	def := slog.LevelInfo
	if IsBetaVersion(version) {
		def = slog.LevelDebug
	}
	level, err := logLevel(env, def)
	if err != nil {
		return Config{}, err
	}
	rt, err := runtimeDir(env)
	if err != nil {
		return Config{}, err
	}
	cp, _ := env.Lookup(EnvCrashPoint)
	return Config{DataDir: dir, LogLevel: level, RuntimeDir: rt, CrashPoint: cp}, nil
}

// TriggerCrashPoint terminates the process immediately with CrashExitCode when
// armed matches point. When armed is empty it is a zero-cost no-op. An
// optional custom exit callback may be passed by tests (defaulting to os.Exit).
func TriggerCrashPoint(armed, point string, exitFn ...func(int)) {
	if armed == "" || armed != point {
		return
	}
	exit := os.Exit
	if len(exitFn) > 0 && exitFn[0] != nil {
		exit = exitFn[0]
	}
	exit(CrashExitCode)
}

// runtimeDir resolves the runtime base for sockets that do not fit the data
// directory (host-api §3). XDG_RUNTIME_DIR must be absolute when set: fugue
// trust-checks and binds sockets inside it, and a relative value cannot name
// a place it can defend, so it is rejected like a relative data directory.
// Otherwise fugue owns a per-user directory under the OS temp dir.
func runtimeDir(env Env) (string, error) {
	if v, ok := env.Lookup(EnvRuntimeDir); ok && v != "" {
		if !filepath.IsAbs(v) {
			return "", errcode.New(errcode.InvalidArgument, EnvRuntimeDir+" must be an absolute path")
		}
		return filepath.Clean(v), nil
	}
	return filepath.Join(os.TempDir(), fmt.Sprintf("fugue-%d", os.Getuid())), nil
}

// ResolveRuntimeDir is the runtime base the host uses for sockets, for callers
// that must keep out of it (ReadLocalImage).
func ResolveRuntimeDir(env Env) (string, error) { return runtimeDir(env) }

func dataDir(env Env, userConfigDir func() (string, error)) (string, error) {
	if v, ok := env.Lookup(EnvDataDir); ok {
		if !filepath.IsAbs(v) {
			return "", errcode.New(errcode.InvalidArgument, EnvDataDir+" must be an absolute path")
		}
		return filepath.Clean(v), nil
	}
	base, err := userConfigDir()
	if err != nil {
		return "", errcode.Wrap(errcode.FailedPrecondition, "no user configuration directory; set "+EnvDataDir, err)
	}
	return filepath.Join(base, dataDirName), nil
}

// IsBetaVersion reports whether version is a SemVer prerelease with a "beta"
// identifier, such as 0.0.1-beta.1 or v0.0.1-beta.2. Stable versions, "dev" and
// other prereleases (rc) are not beta.
func IsBetaVersion(version string) bool {
	v := strings.TrimPrefix(version, "v")
	v, _, _ = strings.Cut(v, "+")
	core, pre, ok := strings.Cut(v, "-")
	if !ok || strings.Count(core, ".") != 2 {
		return false
	}
	for _, id := range strings.Split(pre, ".") {
		if id == "beta" {
			return true
		}
	}
	return false
}

func logLevel(env Env, def slog.Level) (slog.Level, error) {
	v, ok := env.Lookup(EnvLogLevel)
	if !ok || v == "" {
		return def, nil
	}
	switch strings.ToLower(v) {
	case "debug":
		return slog.LevelDebug, nil
	case "info":
		return slog.LevelInfo, nil
	case "warn":
		return slog.LevelWarn, nil
	case "error":
		return slog.LevelError, nil
	default:
		return 0, errcode.New(errcode.InvalidArgument, fmt.Sprintf("%s must be debug, info, warn or error, not %q", EnvLogLevel, v))
	}
}
