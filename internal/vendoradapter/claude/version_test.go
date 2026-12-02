package claude

// VR-08 v0.14: the probe reads the version and never judges it. The fixtures
// recorded from 2.1.319 and 2.1.331 stay as conformance evidence.

import (
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/vendor"
)

func TestParseVersionAcceptsCLIOutputShapes(t *testing.T) {
	t.Parallel()
	parsed, ok := ParseVersion(fixtureCLI)
	if !ok {
		t.Fatal("the fixture version string no longer parses")
	}
	if diff := cmp.Diff(Version{Major: 2, Minor: 1, Patch: 319}, parsed); diff != "" {
		t.Errorf("parse mismatch (-want +got):\n%s", diff)
	}
	for _, in := range []string{"2.1.319 (Claude Code)", fixtureCLI, "2.1.319-beta.1", "  3.0.0 (Claude Code)  "} {
		if _, ok := ParseVersion(in); !ok {
			t.Errorf("ParseVersion(%q) rejected a CLI shape", in)
		}
	}
	for _, bad := range []string{"", "claude", "2.1", "x.y.z", "2.1.319.4.5"} {
		if _, ok := ParseVersion(bad); ok {
			t.Errorf("ParseVersion(%q) accepted a non-version", bad)
		}
	}
}

func TestAnyVersionProbesOkWithoutAWarning(t *testing.T) {
	t.Parallel()
	for _, out := range []string{evidenceCLI, "2.1.334 (Claude Code)", futureCLI, "0.0.1"} {
		if got := vendor.FormatVersion(out); got == "" {
			t.Errorf("FormatVersion(%q) is empty, want the version", out)
		}
	}
	a := NewAdapter(nil, WithBinary(fakeClaudeBinary(t)))
	report, err := a.Probe(t.Context(), vendor.AccountHome{ConfigDir: fakeFutureVersionConfigDir})
	if err != nil {
		t.Fatalf("probe with an imagined future version failed: %v", err)
	}
	if report.Version != futureCLI {
		t.Fatalf("probe version = %q, want %s reported as is", report.Version, futureCLI)
	}
}
