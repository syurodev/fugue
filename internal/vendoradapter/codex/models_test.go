package codex

// The model listing over the fake codex binary (this test binary re-execed):
// cursor pagination, hidden entries dropped, the neutral directory and the
// bare listing argv, the typed timeout that stops the process, and the typed
// not-found for a missing binary (FUG-125).

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

func listingAdapter(t *testing.T, opts ...Option) *Adapter {
	t.Helper()
	defaults := make([]Option, 0, 2+len(opts))
	defaults = append(defaults, WithBinary(fakeCodexBinary(t)), WithListingDir(t.TempDir()))
	return NewAdapter(nil, append(defaults, opts...)...)
}

// recordedListingSpawn runs one listing against the record sentinel and
// returns the argv the fake recorded, asserting the directory is the neutral
// one the adapter was configured with.
func recordedListingSpawn(t *testing.T, a *Adapter, dir string) []string {
	t.Helper()
	record := filepath.Join(t.TempDir(), "listing-spawn.json")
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

func TestModelListingFollowsPagesAndDropsHidden(t *testing.T) {
	t.Parallel()
	a := listingAdapter(t)
	models, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeListingPagedConfigDir})
	if err != nil {
		t.Fatal(err)
	}
	if len(models) != 2 {
		t.Fatalf("models = %d entries, want the two visible ones (the hidden entry dropped)", len(models))
	}
	if models[0].ID != "m-first" || models[0].Label != "First" || models[0].IsDefault {
		t.Fatalf("models[0] = %+v, want the first page entry", models[0])
	}
	if models[1].ID != "m-default" || !models[1].IsDefault {
		t.Fatalf("models[1] = %+v, want the second page entry with the default marker", models[1])
	}
	// FUG-222: an entry without supportedReasoningEfforts is unknown; codex's
	// "none" is outside Fugue's set and dropped.
	if models[0].EffortsKnown || len(models[0].Efforts) != 0 {
		t.Fatalf("models[0] efforts = %v known=%v, want unknown", models[0].Efforts, models[0].EffortsKnown)
	}
	if !models[1].EffortsKnown || !slices.Equal(models[1].Efforts, []string{"low", "xhigh"}) {
		t.Fatalf("models[1] efforts = %v known=%v, want low,xhigh known", models[1].Efforts, models[1].EffortsKnown)
	}
}

func TestModelListingRunsInTheNeutralDirectoryWithoutSessionFlags(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	a := NewAdapter(nil, WithBinary(fakeCodexBinary(t)), WithListingDir(dir))
	argv := recordedListingSpawn(t, a, dir)
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	if len(argv) != 2 || argv[0] != exe || argv[1] != codexAppServerArg {
		t.Fatalf("listing argv = %v, want [binary %s]", argv, codexAppServerArg)
	}
}

func TestModelListingTimeoutStopsTheProcess(t *testing.T) {
	t.Parallel()
	a := listingAdapter(t, WithListingTimeout(250*time.Millisecond))
	_, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeListingHangConfigDir})
	if errcode.CodeOf(err) != errcode.DeadlineExceeded {
		t.Fatalf("error = %v, want the typed listing timeout", err)
	}
	// The process tree is gone: goleak.VerifyTestMain fails the package if
	// the hang fake survived the stop order.
}

func TestModelListingWithoutBinaryIsTyped(t *testing.T) {
	t.Parallel()
	a := NewAdapter(nil, WithBinary(filepath.Join(t.TempDir(), "missing-codex")), WithListingDir(t.TempDir()))
	_, err := a.ListModels(t.Context(), vendor.AccountHome{})
	if errcode.CodeOf(err) != errcode.NotFound {
		t.Fatalf("error = %v, want the typed not-found", err)
	}
}

func TestModelListingWithoutListingDirFailsClosed(t *testing.T) {
	t.Parallel()
	a := NewAdapter(nil, WithBinary(fakeCodexBinary(t)))
	_, err := a.ListModels(t.Context(), vendor.AccountHome{})
	if errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("error = %v, want the typed listing-directory precondition", err)
	}
}
