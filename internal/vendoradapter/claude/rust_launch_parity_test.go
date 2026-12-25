package claude

// FUG-618: the launch vectors the Rust port (core/crates/claude) is checked
// against: the argv and environment this host builds for one start spec, or
// the fact that it refuses the spec. Regenerate with -update.

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/vendor"
)

type rustLaunchCase struct {
	Name           string   `json:"name"`
	Model          string   `json:"model"`
	Effort         string   `json:"effort"`
	Mode           string   `json:"mode"`
	Resume         string   `json:"resume"`
	BridgeBinary   string   `json:"bridge_binary"`
	BridgeSocket   string   `json:"bridge_socket"`
	PreApproved    []string `json:"pre_approved"`
	Token          string   `json:"token"`
	ConfigDir      string   `json:"config_dir"`
	Argv           []string `json:"argv"`
	Env            []string `json:"env"`
	Refused        bool     `json:"refused"`
	StricterInRust bool     `json:"stricter_in_rust"`
}

type rustLaunch struct {
	HostEnv []string         `json:"host_env"`
	Listing []string         `json:"listing"`
	Cases   []rustLaunchCase `json:"cases"`
}

// The resume ids are made up. The committed file names them by placeholder, because a fixture
// carries no UUID (TestFixturesContainNoHostIdentity); the Rust test puts them back.
const (
	rustResumeID      = "018e3a24-7ef5-7000-8000-000000000001"
	rustResumeIDUpper = "018E3A24-7EF5-7000-8000-000000000001"
)

func rustLaunchInputs() []rustLaunchCase {
	bridge := func(c rustLaunchCase) rustLaunchCase {
		c.BridgeBinary, c.BridgeSocket = "/opt/fugue <1>/fugue", "/run/fugue/a&b.sock"
		return c
	}
	return []rustLaunchCase{
		{Name: "bare"},
		{Name: "profile", Model: "claude-opus-4-6[1m]", Effort: "xhigh", Mode: modePlan, Resume: rustResumeID, ConfigDir: "/homes/work", Token: "token-value"},
		bridge(rustLaunchCase{Name: "bridge"}),
		bridge(rustLaunchCase{Name: "bridge_pre_approved", PreApproved: []string{"team_status", "Task2"}}),
		{Name: "pre_approved_without_bridge", PreApproved: []string{"team_status"}},
		{Name: "model_flag", Model: "--permission-mode"},
		{Name: "model_dash", Model: "-p"},
		{Name: "model_space", Model: "x y"},
		{Name: "model_blank", Model: "   "},
		{Name: "model_unicode", Model: "môdel"},
		{Name: "effort_unknown", Effort: "ultra"},
		{Name: "mode_bypass", Mode: "bypassPermissions"},
		{Name: "resume_path", Resume: "../x"},
		{Name: "resume_flag", Resume: "--add-dir=/"},
		{Name: "resume_upper", Resume: rustResumeIDUpper},
		bridge(rustLaunchCase{Name: "pre_approved_pattern", PreApproved: []string{"team_*"}}),
		bridge(rustLaunchCase{Name: "pre_approved_empty", PreApproved: []string{""}}),
		{Name: "bridge_relative", BridgeBinary: "not-absolute", BridgeSocket: "/run/s"},
		{Name: "bridge_socket_relative", BridgeBinary: "/bin/fugue", BridgeSocket: "s"},
	}
}

func TestLaunchVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := rustLaunch{
		HostEnv: []string{
			"PATH=/opt/tools", "HOME=/home/REDACTED", "USER=u", "LOGNAME=u", "LANG=C.UTF-8", "TERM=xterm",
			"ANTHROPIC_API_KEY=k", "CLAUDE_CONFIG_DIR=/host/claude", "FUGUE_SESSION_TOKEN=host", "SHELL=/bin/sh",
		},
	}
	listing, err := BuildListingArgv("/bin/claude")
	if err != nil {
		t.Fatal(err)
	}
	got.Listing = listing
	for _, c := range rustLaunchInputs() {
		spec := vendor.StartSpec{
			Model: c.Model, Effort: c.Effort, PermissionMode: c.Mode, ResumeSessionID: c.Resume,
			Bridge:       vendor.Bridge{Binary: c.BridgeBinary, Socket: c.BridgeSocket, PreApproved: c.PreApproved},
			SessionToken: redact.NewSecret(c.Token),
			Home:         vendor.AccountHome{ConfigDir: c.ConfigDir},
			HostEnv:      got.HostEnv,
		}
		argv, refused := BuildArgv("/bin/claude", &spec)
		if refused != nil {
			c.Refused = true
		} else {
			c.Argv, c.Env = argv, SessionEnv(&spec)
		}
		got.Cases = append(got.Cases, c)
	}
	encoded, err := json.MarshalIndent(got, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	encoded = []byte(strings.NewReplacer(rustResumeID, "RESUME_ID", rustResumeIDUpper, "RESUME_ID_UPPER").Replace(string(encoded)))
	path := filepath.Join("testdata", "rust", "launch.json")
	if goldensRequested() {
		if writeErr := os.WriteFile(path, append(encoded, '\n'), 0o600); writeErr != nil {
			t.Fatal(writeErr)
		}
		return
	}
	if diff := cmp.Diff(string(readFile(t, path)), string(encoded)+"\n"); diff != "" {
		t.Errorf("%s is stale, run with -update (-want +got):\n%s", path, diff)
	}
}
