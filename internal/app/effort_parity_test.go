package app

import (
	"slices"
	"testing"

	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendor"
)

// FUG-222: the vendor listing filter and the teams effort validator keep two
// copies of Fugue's effort set; this keeps them from drifting.
func TestListingEffortSetMatchesTeamsEfforts(t *testing.T) {
	t.Parallel()
	all := []teams.Effort{teams.EffortLow, teams.EffortMedium, teams.EffortHigh, teams.EffortXHigh, teams.EffortMax}
	raw := make([]string, 0, len(all)+3)
	for _, e := range all {
		if !teams.IsValidEffort(e) {
			t.Fatalf("teams effort %q is not valid", e)
		}
		raw = append(raw, string(e))
	}
	raw = append(raw, "none", "minimal", "ultra")
	kept := vendor.NormalizeEfforts(raw)
	for _, e := range all {
		if !slices.Contains(kept, string(e)) {
			t.Errorf("NormalizeEfforts drops teams effort %q", e)
		}
	}
	for _, level := range kept {
		if !teams.IsValidEffort(teams.Effort(level)) {
			t.Errorf("NormalizeEfforts keeps %q, which teams rejects", level)
		}
	}
}
