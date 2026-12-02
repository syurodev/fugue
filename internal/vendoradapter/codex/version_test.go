package codex

// VR-08 v0.14: the probe reads the version and never judges it. The fixtures
// recorded from 0.167.0 stay as conformance evidence.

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
	if diff := cmp.Diff(Version{Major: 0, Minor: 167, Patch: 0}, parsed); diff != "" {
		t.Errorf("parse mismatch (-want +got):\n%s", diff)
	}
	for _, in := range []string{"codex-cli 0.167.0", "0.167.0-beta.1", "  0.167.0  "} {
		if _, ok := ParseVersion(in); !ok {
			t.Errorf("ParseVersion(%q) rejected a CLI shape", in)
		}
	}
	for _, bad := range []string{"", "codex", "0.167", "x.y.z"} {
		if _, ok := ParseVersion(bad); ok {
			t.Errorf("ParseVersion(%q) accepted a non-version", bad)
		}
	}
}

func TestAnyVersionProbesAndStartsWithoutAWarning(t *testing.T) {
	t.Parallel()
	a := NewAdapter(nil, WithBinary(fakeCodexBinary(t)))
	home := vendor.AccountHome{ConfigDir: fakeFutureVersionConfigDir}
	report, err := a.Probe(t.Context(), home)
	if err != nil {
		t.Fatalf("Probe with an imagined future version failed: %v", err)
	}
	if report.Version != futureCLI {
		t.Fatalf("probe version = %q, want %s reported as is", report.Version, futureCLI)
	}

	sess, err := a.Start(t.Context(), &vendor.StartSpec{
		Cwd:       t.TempDir(),
		Home:      home,
		SessionID: "session-future-version",
	})
	if err != nil {
		t.Fatalf("Start with an imagined future version failed: %v", err)
	}
	defer closeTestSession(t, sess)

	codexSess, ok := sess.(*Session)
	if !ok {
		t.Fatalf("expected *Session, got %T", sess)
	}
	var gotInit *Init
	for obs := range codexSess.Observations() {
		if obs.Init != nil {
			gotInit = obs.Init
			break
		}
	}
	if gotInit == nil || gotInit.Version != futureCLI {
		t.Fatalf("init observation = %+v, want version %s", gotInit, futureCLI)
	}
}
