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

func listingTestAdapter(t *testing.T, opts ...Option) *Adapter {
	t.Helper()
	defaults := []Option{WithBinary(fakeClaudeExe(t)), WithListingDir(t.TempDir())}
	return NewAdapter(nil, append(defaults, opts...)...)
}

func TestModelListingParsesTheMeasuredShape(t *testing.T) {
	t.Parallel()
	a := listingTestAdapter(t)
	models, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeListingRecordPrefix + filepath.Join(t.TempDir(), "spawn.json")})
	if err != nil {
		t.Fatal(err)
	}
	if len(models) != 3 {
		t.Fatalf("models = %d entries, want the three measured entries", len(models))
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

func TestModelListingArgvCarriesTheMeasuredFlags(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	record := filepath.Join(dir, "listing-spawn.json")
	a := listingTestAdapter(t, WithListingDir(dir))
	_, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeListingRecordPrefix + record})
	if err != nil {
		t.Fatal(err)
	}
	raw, err := os.ReadFile(record)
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
	for _, want := range []string{"--setting-sources", "project", "--mcp-config", `{"mcpServers":{}}`, "--strict-mcp-config"} {
		if !slices.Contains(spawn.Argv, want) {
			t.Fatalf("listing argv %v misses the measured flag %q", spawn.Argv, want)
		}
	}
	if slices.Contains(spawn.Argv, "--bare") {
		t.Fatalf("listing argv %v carries --bare, which degrades the login", spawn.Argv)
	}
	for _, banned := range []string{"--resume", "--permission-prompt-tool", "--dangerously-skip-permissions"} {
		if slices.Contains(spawn.Argv, banned) {
			t.Fatalf("listing argv %v carries the session flag %q", spawn.Argv, banned)
		}
	}
	// The child sees the resolved path of the neutral directory.
	wantDir, err := filepath.EvalSymlinks(dir)
	if err != nil {
		t.Fatal(err)
	}
	if spawn.Cwd != wantDir {
		t.Fatalf("listing cwd = %q, want the neutral directory %q", spawn.Cwd, wantDir)
	}
	if mcpIndex := slices.Index(spawn.Argv, "--mcp-config"); mcpIndex >= 0 && mcpIndex+1 < len(spawn.Argv) {
		if !strings.Contains(spawn.Argv[mcpIndex+1], `"mcpServers":{}`) {
			t.Fatalf("listing MCP config = %q, want the empty strict configuration", spawn.Argv[mcpIndex+1])
		}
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
