package agy

// The model listing over the fake agy binary (this test binary re-execed):
// the TSV rows parse, non-row lines are skipped, the listing runs in the
// neutral directory with the CLI's own subcommand, the timeout stops the
// process, and a missing binary is typed not-found (FUG-125).

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

func listingTestAdapter(t *testing.T, opts ...Option) *Adapter {
	t.Helper()
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	defaults := make([]Option, 0, 2+len(opts))
	defaults = append(defaults, WithBinary(exe), WithListingDir(t.TempDir()))
	return NewAdapter(nil, append(defaults, opts...)...)
}

func TestModelListingParsesTheTSVRows(t *testing.T) {
	t.Parallel()
	a := listingTestAdapter(t)
	models, err := a.ListModels(t.Context(), vendor.AccountHome{})
	if err != nil {
		t.Fatal(err)
	}
	if len(models) != 3 {
		t.Fatalf("models = %d entries, want the three tab-separated rows (the non-row line skipped)", len(models))
	}
	if models[0].ID != "gemini-4-neon-high" || models[0].Label != "Gemini 4 Neon (High)" || models[0].IsDefault {
		t.Fatalf("models[0] = %+v, want the first row without a default marker", models[0])
	}
	if models[2].ID != "claude-opus-5-5-low" {
		t.Fatalf("models[2] = %+v, want the last row", models[2])
	}
}

func TestModelListingRunsInTheNeutralDirectory(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	record := filepath.Join(t.TempDir(), "listing-spawn.json")
	a := listingTestAdapter(t, WithListingDir(dir))
	_, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeModelsRecordPrefix + record})
	if err != nil {
		t.Fatal(err)
	}
	// The child sees the resolved path of the neutral directory.
	wantDir, err := filepath.EvalSymlinks(dir)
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
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	if len(spawn.Argv) != 2 || spawn.Argv[0] != exe || spawn.Argv[1] != "models" {
		t.Fatalf("listing argv = %v, want [binary models]", spawn.Argv)
	}
	if spawn.Cwd != wantDir {
		t.Fatalf("listing cwd = %q, want the neutral directory %q", spawn.Cwd, wantDir)
	}
}

func TestModelListingTimeoutStopsTheProcess(t *testing.T) {
	t.Parallel()
	a := listingTestAdapter(t, WithListingTimeout(250*time.Millisecond))
	_, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeModelsHangConfigDir})
	if errcode.CodeOf(err) != errcode.DeadlineExceeded {
		t.Fatalf("error = %v, want the typed listing timeout", err)
	}
	// The process tree is gone: goleak.VerifyTestMain fails the package if
	// the hang fake survived the stop order.
}

func TestModelListingWithoutBinaryIsTyped(t *testing.T) {
	t.Parallel()
	a := NewAdapter(nil, WithBinary(filepath.Join(t.TempDir(), "missing-agy")), WithListingDir(t.TempDir()))
	_, err := a.ListModels(t.Context(), vendor.AccountHome{})
	if errcode.CodeOf(err) != errcode.NotFound {
		t.Fatalf("error = %v, want the typed not-found", err)
	}
}
