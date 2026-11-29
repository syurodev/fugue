package codex

// The model listing over the fake codex binary (this test binary re-execed):
// cursor pagination, hidden entries dropped, the neutral directory and the
// bare listing argv, the typed timeout that stops the process, and the typed
// not-found for a missing binary (FUG-125).

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

func listingAdapter(t *testing.T, opts ...Option) *Adapter {
	t.Helper()
	defaults := []Option{WithBinary(fakeCodexBinary(t)), WithListingDir(t.TempDir())}
	return NewAdapter(nil, append(defaults, opts...)...)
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
}

func TestModelListingRunsInTheNeutralDirectoryWithoutSessionFlags(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	record := filepath.Join(t.TempDir(), "listing-spawn.json")
	a := NewAdapter(nil, WithBinary(fakeCodexBinary(t)), WithListingDir(dir))
	_, err := a.ListModels(t.Context(), vendor.AccountHome{ConfigDir: fakeListingRecordPrefix + record})
	if err != nil {
		t.Fatal(err)
	}
	// The child sees the resolved path of the neutral directory.
	wantDir, err := filepath.EvalSymlinks(dir)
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
	exe, _ := os.Executable()
	if len(spawn.Argv) != 2 || spawn.Argv[0] != exe || spawn.Argv[1] != "app-server" {
		t.Fatalf("listing argv = %v, want [binary app-server]", spawn.Argv)
	}
	if spawn.Cwd != wantDir {
		t.Fatalf("listing cwd = %q, want the neutral directory %q", spawn.Cwd, wantDir)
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
