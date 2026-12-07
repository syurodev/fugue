package claude

// The model listing over the fake claude binary (this test binary re-execed):
// the measured 2.1.331 models shape parses with the "default" alias as the
// vendor's own default marker, the listing argv carries the measured no-MCP
// and no-hooks flags and runs in the neutral directory, the error answer is
// typed, the timeout stops the process, and a missing binary is typed
// not-found (FUG-125).

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// The listing flags and the session-only flags the listing argv must and must
// not carry (FUG-125).
const (
	listingMCPFlag      = "--mcp-config"
	listingPromptTool   = "--permission-prompt-tool"
	listingResumeFlag   = "--resume"
	listingSkipPerms    = "--dangerously-skip-permissions"
	listingRecordSuffix = "listing-spawn.json"
)

func listingTestAdapter(t *testing.T, opts ...Option) *Adapter {
	t.Helper()
	defaults := make([]Option, 0, 2+len(opts))
	defaults = append(defaults, WithBinary(fakeClaudeExe(t)), WithListingDir(t.TempDir()))
	return NewAdapter(nil, append(defaults, opts...)...)
}

// recordedListingSpawn runs one listing against the record sentinel and
// returns the argv and working directory the fake recorded, asserting the
// directory is the neutral one the adapter was configured with.
func recordedListingSpawn(t *testing.T, a *Adapter, dir string) []string {
	t.Helper()
	record := filepath.Join(t.TempDir(), listingRecordSuffix)
	_, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeListingRecordPrefix + record})
	if err != nil {
		t.Fatal(err)
	}
	raw, err := os.ReadFile(filepath.Clean(record))
	if err != nil {
		t.Fatalf("the fake did not record its spawn: %v", err)
	}
	var spawn struct {
		Argv []string `json:"argv"`
		Cwd  string   `json:"cwd"`
	}
	if json.Unmarshal(raw, &spawn) != nil {
		t.Fatalf("recorded spawn %q is not the documented shape", raw)
	}
	// The child sees the resolved path of the neutral directory.
	wantDir, err := filepath.EvalSymlinks(dir)
	if err != nil {
		t.Fatal(err)
	}
	if spawn.Cwd != wantDir {
		t.Fatalf("listing cwd = %q, want the neutral directory %q", spawn.Cwd, wantDir)
	}
	return spawn.Argv
}

func TestModelListingParsesTheMeasuredShape(t *testing.T) {
	t.Parallel()
	a := listingTestAdapter(t)
	models, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeListingRecordPrefix + filepath.Join(t.TempDir(), listingRecordSuffix)})
	if err != nil {
		t.Fatal(err)
	}
	if len(models) != 4 {
		t.Fatalf("models = %d entries, want the four fixture entries", len(models))
	}
	if models[0].ID != "default" || !models[0].IsDefault || models[0].Label != "Default model" {
		t.Fatalf("models[0] = %+v, want the default alias entry with the marker", models[0])
	}
	if models[1].ID != "claude-sonnet-5" || models[1].IsDefault || models[1].Label != "Sonnet" {
		t.Fatalf("models[1] = %+v, want the concrete entry without a marker", models[1])
	}
	if models[2].ID != "claude-haiku-4-5-20251001" || models[2].Label != "Haiku" {
		t.Fatalf("models[2] = %+v, want the concrete entry with the vendor's label", models[2])
	}
}

// FUG-222: each model carries the levels its own entry lists, restricted to
// Fugue's set; an entry without effort fields is unknown, not "none".
func TestModelListingCarriesPerModelEffortLevels(t *testing.T) {
	t.Parallel()
	a := listingTestAdapter(t)
	models, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeListingRecordPrefix + filepath.Join(t.TempDir(), listingRecordSuffix)})
	if err != nil {
		t.Fatal(err)
	}
	// Index 1 drops "ultra" and the duplicate; index 2 is an older CLI with no
	// effort fields; index 3 has supportsEffort=false.
	const high = "high"
	want := []struct {
		efforts []string
		known   bool
	}{
		{[]string{high}, true},
		{[]string{high, "medium"}, true},
		{nil, false},
		{[]string{}, true},
	}
	for i, w := range want {
		if models[i].EffortsKnown != w.known || !slices.Equal(models[i].Efforts, w.efforts) {
			t.Errorf("models[%d] efforts = %v known=%v, want %v known=%v", i, models[i].Efforts, models[i].EffortsKnown, w.efforts, w.known)
		}
	}
}

func TestModelListingArgvCarriesTheMeasuredFlags(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	a := listingTestAdapter(t, WithListingDir(dir))
	argv := recordedListingSpawn(t, a, dir)
	assertListingFlagsPresent(t, argv)
	assertListingFlagsAbsent(t, argv)
	assertListingMCPConfigEmpty(t, argv)
}

// assertListingFlagsPresent pins the measured no-MCP and no-hooks flags.
func assertListingFlagsPresent(t *testing.T, argv []string) {
	t.Helper()
	for _, want := range []string{"--setting-sources", "project", listingMCPFlag, `{"mcpServers":{}}`, "--strict-mcp-config"} {
		if !slices.Contains(argv, want) {
			t.Fatalf("listing argv %v misses the measured flag %q", argv, want)
		}
	}
}

// assertListingFlagsAbsent pins the flags a listing never carries: --bare
// degrades the login, the rest belong to sessions only.
func assertListingFlagsAbsent(t *testing.T, argv []string) {
	t.Helper()
	for _, banned := range []string{"--bare", listingResumeFlag, listingPromptTool, listingSkipPerms} {
		if slices.Contains(argv, banned) {
			t.Fatalf("listing argv %v carries the forbidden flag %q", argv, banned)
		}
	}
}

// assertListingMCPConfigEmpty pins the empty strict MCP configuration.
func assertListingMCPConfigEmpty(t *testing.T, argv []string) {
	t.Helper()
	index := slices.Index(argv, listingMCPFlag)
	if index < 0 || index+1 >= len(argv) {
		t.Fatalf("listing argv %v carries no MCP configuration", argv)
	}
	if !strings.Contains(argv[index+1], `"mcpServers":{}`) {
		t.Fatalf("listing MCP config = %q, want the empty strict configuration", argv[index+1])
	}
}

func TestModelListingRunsInTheNeutralDirectory(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	a := listingTestAdapter(t, WithListingDir(dir))
	argv := recordedListingSpawn(t, a, dir)
	if len(argv) < 1 || argv[0] != fakeClaudeExe(t) {
		t.Fatalf("listing argv = %v, want the test binary", argv)
	}
}

func TestModelListingErrorAnswerIsTyped(t *testing.T) {
	t.Parallel()
	a := listingTestAdapter(t)
	_, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeListingErrorConfigDir})
	if errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("error = %v, want the typed refusal", err)
	}
}

func TestModelListingTimeoutStopsTheProcess(t *testing.T) {
	t.Parallel()
	a := listingTestAdapter(t, WithListingTimeout(250*time.Millisecond))
	_, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeListingHangConfigDir})
	if errcode.CodeOf(err) != errcode.DeadlineExceeded {
		t.Fatalf("error = %v, want the typed listing timeout", err)
	}
	// The process tree is gone: goleak.VerifyTestMain fails the package if
	// the hang fake survived the stop order.
}

func TestModelListingWithoutBinaryIsTyped(t *testing.T) {
	t.Parallel()
	a := NewAdapter(nil, WithBinary(filepath.Join(t.TempDir(), "missing-claude")), WithListingDir(t.TempDir()))
	_, err := a.ListModels(t.Context(), vendor.AccountHome{})
	if errcode.CodeOf(err) != errcode.NotFound {
		t.Fatalf("error = %v, want the typed not-found", err)
	}
}

func TestBuildListingArgvRejectsAnEmptyBinary(t *testing.T) {
	t.Parallel()
	if _, err := BuildListingArgv(""); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("error = %v, want the typed invalid argument", err)
	}
}
