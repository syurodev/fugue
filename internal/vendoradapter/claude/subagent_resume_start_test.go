package claude

// FUG-333: the subagents the host passes in StartSpec reach the normalizer of
// a real adapter session.

import (
	"path/filepath"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

func TestStartSeedsTheNormalizerWithTheStoredSubagents(t *testing.T) {
	t.Parallel()
	fixture, err := filepath.Abs(filepath.Join("testdata", "fixtures", resumeFixture))
	if err != nil {
		t.Fatal(err)
	}
	seed := seededSubagent(resumeAgent, resumeTask)
	spec := vendor.StartSpec{
		Cwd:             t.TempDir(),
		Home:            vendor.AccountHome{ConfigDir: fakeReplayResumeConfigDir + ":" + fixture},
		SessionID:       resumeSession,
		ResumeSessionID: "223e4567-e89b-12d3-a456-426614174000",
		Subagents:       []transcript.Item{seed},
	}
	sess, err := NewAdapter(nil, WithBinary(fakeClaudeExe(t))).Start(t.Context(), &spec)
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	defer closeSession(t, t.Context(), sess)
	if _, err = sess.Send(t.Context(), vendor.Input{Text: "resume it"}); err != nil {
		t.Fatal(err)
	}

	var statuses []string
	var steps int
	for obs := range asClaudeSession(t, sess).Observations() {
		for i := range obs.Updates {
			if after := obs.Updates[i].After; after.ID == resumeAgent {
				m := subagentMeta(t, &after)
				statuses, steps = append(statuses, m.Status), m.Steps
			}
		}
	}
	if len(statuses) != 2 || statuses[0] != subagentRunning || statuses[1] != toolSucceeded || steps != 5 {
		t.Fatalf("seeded subagent went through %v (steps %d), want running then succeeded with 5 steps", statuses, steps)
	}
}
