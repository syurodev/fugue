package vendor

import (
	"slices"
	"testing"
)

// FUG-222: vendor effort levels are untrusted. Only Fugue's set survives, in
// the vendor's order, deduplicated and capped.
func TestNormalizeEffortsKeepsOnlyKnownLevels(t *testing.T) {
	t.Parallel()
	const low, high = "low", "high"
	got := NormalizeEfforts([]string{"none", "minimal", low, "HIGH", high, high, "xhigh", "<script>", "max", ""})
	want := []string{low, high, "xhigh", "max"}
	if !slices.Equal(got, want) {
		t.Fatalf("NormalizeEfforts = %v, want %v", got, want)
	}
}

func TestNormalizeEffortsCapsTheList(t *testing.T) {
	t.Parallel()
	raw := make([]string, 0, 5000)
	for range 1000 {
		raw = append(raw, "xhigh", "max", "medium", "xhigh", "max")
	}
	if got := NormalizeEfforts(raw); len(got) > maxModelEfforts {
		t.Fatalf("len = %d, want at most %d", len(got), maxModelEfforts)
	}
}

func TestEffortsOfUnknownStaysUnknown(t *testing.T) {
	t.Parallel()
	efforts, known := EffortsOf(false, []string{"low"})
	if known || efforts != nil {
		t.Fatalf("EffortsOf(false) = %v, %v; want nil, false", efforts, known)
	}
}
