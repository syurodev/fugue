package claude

import (
	"encoding/json"
	"slices"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	testSessionValue = "c2Vzc2lvbi10b2tlbi1mb3ItdGhlLWFyZ3YtdGVzdA"
	testFugueBinary  = "/opt/fugue/bin/fugue"
	testFugueSocket  = "/run/user/1000/fugue/fugue.sock"
)

const (
	envHome = "/home/testuser"
	envUser = "testuser"
	envPath = "/usr/bin:/bin"
	envLang = "en_US.UTF-8"
)

// entries joins name and value pairs into environment entries.
func entries(pairs ...string) []string {
	out := make([]string, 0, len(pairs)/2)
	for i := 0; i+1 < len(pairs); i += 2 {
		out = append(out, pairs[i]+"="+pairs[i+1])
	}
	return out
}

func dirtyHostEnv() []string {
	return entries(
		"PATH", envPath, "HOME", envHome, "USER", envUser, "LOGNAME", envUser, "LANG", envLang, "TERM", "xterm-256color",
		"FUGUE_SECRET_KEY", "super-secret-vault-token-12345",
		vendor.SessionTokenEnv, "a-token-inherited-from-the-host-environment",
		"SYNX_FUGUE_DATA_DIR", envHome+"/.config/Fugue",
		"ANTHROPIC_API_KEY", "sk-ant-live-secret-never-leak",
		"GITHUB_TOKEN", "ghp_secretTokenDoNotPassToProcess",
	)
}

func TestVendorEnvCarriesOnlyTheSessionToken(t *testing.T) {
	t.Parallel()
	base := entries("HOME", envHome, "LANG", envLang, "LOGNAME", envUser, "PATH", envPath, "TERM", "dumb", "USER", envUser)
	sessionBase := append([]string{forwardSubagentTextEnv}, base...)

	without := SessionEnv(&vendor.StartSpec{HostEnv: dirtyHostEnv()})
	if diff := cmp.Diff(sessionBase, without); diff != "" {
		t.Errorf("env without a session token (-want +got):\n%s", diff)
	}

	// Only CLAUDE_CODE_FORWARD_SUBAGENT_TEXT=1 and the session token are added;
	// a token of the same name in the host environment never passes the allowlist.
	want := append([]string{forwardSubagentTextEnv, vendor.SessionTokenEnv + "=" + testSessionValue}, base...)
	with := SessionEnv(&vendor.StartSpec{HostEnv: dirtyHostEnv(), SessionToken: redact.NewSecret(testSessionValue)})
	if diff := cmp.Diff(want, with); diff != "" {
		t.Errorf("env with a session token (-want +got):\n%s", diff)
	}
	if got := ProbeEnv(dirtyHostEnv(), vendor.AccountHome{}); cmp.Diff(base, got) != "" {
		t.Errorf("the probe env carries more than the allowlist: %v", got)
	}
}

const testPreApprovedDone = "fugue_task_done"

func TestSessionArgvCarriesTheFugueBridgeAndNoToken(t *testing.T) {
	t.Parallel()
	spec := &vendor.StartSpec{
		Model: testModelSonnet, SessionToken: redact.NewSecret(testSessionValue),
		Bridge: vendor.Bridge{Binary: testFugueBinary, Socket: testFugueSocket, PreApproved: []string{testPreApprovedDone, "fugue_team_read"}},
	}
	argv, err := BuildArgv(defaultTestClaudeBinary, spec)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(strings.Join(argv, "\x00"), testSessionValue) {
		t.Fatal("the session token is in argv")
	}
	tail := argv[len(argv)-2:]
	if tail[0] != listingMCPFlag {
		t.Fatalf("argv tail = %q, want --mcp-config <json>", tail)
	}
	assertFlagValue(t, argv, "--permission-prompt-tool", "stdio")
	// One exact name per pre-approved tool, then --mcp-config last.
	allowAt := slices.Index(argv, "--allowedTools")
	if want := []string{"--allowedTools", "mcp__fugue__fugue_task_done", "mcp__fugue__fugue_team_read", listingMCPFlag}; allowAt < 0 || !slices.Equal(argv[allowAt:allowAt+4], want) {
		t.Fatalf("argv = %q, want %q", argv, want)
	}
	// VR-04 (FUG-119): the default keeps the user's and the project's MCP
	// servers, so strict must not appear anywhere in the argv.
	if slices.Contains(argv, "--strict-mcp-config") {
		t.Fatalf("argv = %q, want no --strict-mcp-config", argv)
	}
	var got map[string]map[string]mcpServer
	if err := json.Unmarshal([]byte(tail[1]), &got); err != nil {
		t.Fatal(err)
	}
	want := map[string]map[string]mcpServer{"mcpServers": {"fugue": {
		Type: "stdio", Command: testFugueBinary, Args: []string{"mcp-bridge", "--socket", testFugueSocket},
		Env: map[string]string{vendor.SessionTokenEnv: "${" + vendor.SessionTokenEnv + "}"},
	}}}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Errorf("mcp config (-want +got):\n%s", diff)
	}
	// Fugue's own flags come after every profile argument; the profile part
	// is free of the denylist.
	profile, profileErr := BuildArgv(defaultTestClaudeBinary, &vendor.StartSpec{Model: testModelSonnet})
	if profileErr != nil {
		t.Fatal(profileErr)
	}
	for _, arg := range profile[1 : len(profile)-2] {
		if IsDenylistedFlag(arg) {
			t.Errorf("denylisted flag %q among the profile arguments", arg)
		}
	}
}

// TestNoArgvEverCarriesAWildcardAllowRule pins the opt-in rule of FUG-232:
// no pre-approved list, valid or not, can put a pattern after --allowedTools.
func TestNoArgvEverCarriesAWildcardAllowRule(t *testing.T) {
	t.Parallel()
	bridge := vendor.Bridge{Binary: testFugueBinary, Socket: testFugueSocket}
	for _, names := range [][]string{nil, {testPreApprovedDone}, {testPreApprovedDone, "fugue_task_ask", "fugue_team_read"}} {
		bridge.PreApproved = names
		argv, err := BuildArgv(defaultTestClaudeBinary, &vendor.StartSpec{Model: testModelSonnet, Bridge: bridge})
		if err != nil {
			t.Fatal(err)
		}
		for i, arg := range argv {
			if strings.Contains(arg, "*") && argv[i-1] != listingMCPFlag {
				t.Errorf("argv %q carries a wildcard at %q", argv, arg)
			}
		}
		if len(names) == 0 && slices.Contains(argv, "--allowedTools") {
			t.Errorf("argv %q has an allow rule without a pre-approved tool", argv)
		}
	}
	for _, bad := range []string{"*", "fugue_*", "", "fugue task", "fugue-task", listingMCPFlag, "a,b", strings.Repeat("a", 65)} {
		bridge.PreApproved = []string{testPreApprovedDone, bad}
		if _, err := BuildArgv(defaultTestClaudeBinary, &vendor.StartSpec{Bridge: bridge}); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Errorf("pre-approved name %q = %v, want invalid_argument", bad, err)
		}
	}
}

// TestSessionArgvAsksTheHostWithoutABridge pins the FUG-232 handshake: the
// CLI sends can_use_tool only with --permission-prompt-tool stdio, bridge or
// not, and the allow rule exists only when the bridge does.
func TestSessionArgvAsksTheHostWithoutABridge(t *testing.T) {
	t.Parallel()
	argv, err := BuildArgv(defaultTestClaudeBinary, &vendor.StartSpec{PermissionMode: modeDefault})
	if err != nil {
		t.Fatal(err)
	}
	assertFlagValue(t, argv, "--permission-prompt-tool", "stdio")
	if slices.Contains(argv, "--allowedTools") || slices.Contains(argv, "--permission-mode") {
		t.Fatalf("argv = %q, want no allow rule without a bridge and no --permission-mode", argv)
	}
}

func assertFlagValue(t *testing.T, argv []string, flag, want string) {
	t.Helper()
	i := slices.Index(argv, flag)
	if i < 0 || i+1 >= len(argv) || argv[i+1] != want {
		t.Fatalf("argv = %q, want %s %s", argv, flag, want)
	}
	if slices.Index(argv[i+1:], flag) >= 0 {
		t.Fatalf("argv = %q, %s appears twice", argv, flag)
	}
}

func TestProfileStillCannotSetTheMCPFlags(t *testing.T) {
	t.Parallel()
	bridge := vendor.Bridge{Binary: testFugueBinary, Socket: testFugueSocket}
	for _, denied := range []string{listingMCPFlag, "--mcp-config={}", "--permission-prompt-tool", "--permission-prompt-tool=mcp__x__y", "--allowedTools", "--allowed-tools"} {
		for _, spec := range []vendor.StartSpec{{Model: denied, Bridge: bridge}, {Effort: denied, Bridge: bridge}, {ResumeSessionID: denied, Bridge: bridge}} {
			if _, err := BuildArgv(defaultTestClaudeBinary, &spec); errcode.CodeOf(err) != errcode.InvalidArgument {
				t.Errorf("profile value %q = %v, want invalid_argument", denied, err)
			}
		}
	}
	for _, relative := range []vendor.Bridge{{Binary: "fugue", Socket: testFugueSocket}, {Binary: testFugueBinary, Socket: "fugue.sock"}} {
		if _, err := BuildArgv(defaultTestClaudeBinary, &vendor.StartSpec{Bridge: relative}); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Errorf("relative bridge path %+v = %v, want invalid_argument", relative, err)
		}
	}
}
