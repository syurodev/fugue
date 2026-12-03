package app

import (
	"fmt"
	"math"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

func TestUsageFromTotalsUsesIntegerMinorUnits(t *testing.T) {
	t.Parallel()
	got := usageFromTotals(&vendorstore.SessionUsageTotals{InputTokens: 3, OutputTokens: 4, CacheTokens: 5, Cost: 1.235})
	want := UsageView{InputTokens: 3, OutputTokens: 4, CachedTokens: 5, CostMinor: 124, Currency: usageCurrency}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("usage mismatch (-want +got):\n%s", diff)
	}
	sub := usageFromTotals(&vendorstore.SessionUsageTotals{InputTokens: 1})
	if sub.Currency != "" || sub.CostMinor != 0 {
		t.Fatalf("subscription usage = %+v, want no price", sub)
	}
}

func TestSumUsageMixedCurrenciesKeepTokensOnly(t *testing.T) {
	t.Parallel()
	same := []TaskNodeView{
		{Usage: UsageView{InputTokens: 1, CostMinor: 100, Currency: usageCurrency}},
		{Usage: UsageView{InputTokens: 2}},
		{Usage: UsageView{InputTokens: 3, CostMinor: 50, Currency: usageCurrency}},
	}
	if got := sumUsage(same); got.CostMinor != 150 || got.Currency != usageCurrency || got.InputTokens != 6 {
		t.Fatalf("same-currency total = %+v", got)
	}
	mixed := []TaskNodeView{
		{Usage: UsageView{InputTokens: 1, CostMinor: 100, Currency: usageCurrency}},
		{Usage: UsageView{InputTokens: 2, CostMinor: 90, Currency: "EUR"}},
	}
	if got := sumUsage(mixed); got.CostMinor != 0 || got.Currency != "" || got.InputTokens != 3 {
		t.Fatalf("mixed-currency total = %+v, want tokens only", got)
	}
}

func TestNormalizeToolNameDropsPathsAndArguments(t *testing.T) {
	t.Parallel()
	for _, raw := range []string{"", "Bash -c rm", "/etc/passwd", "a/b", "sk-ant=secret ", strings.Repeat("x", 65)} {
		if _, _, ok := normalizeToolName(raw); ok {
			t.Fatalf("normalizeToolName(%q) accepted an unsafe name", raw)
		}
	}
	if name, kind, ok := normalizeToolName(boardTestMCPTool); !ok || kind != toolKindMCP || name != boardTestMCPTool {
		t.Fatalf("mcp tool = (%q, %q, %v)", name, kind, ok)
	}
	if _, kind, ok := normalizeToolName("Bash"); !ok || kind != toolKindBuiltin {
		t.Fatalf("builtin tool kind = %q ok=%v", kind, ok)
	}
}

func TestAggregateToolsIsDeterministicAndCapped(t *testing.T) {
	t.Parallel()
	counts := make([]vendorstore.ToolCallCount, 0, 100)
	for i := range 100 {
		counts = append(counts, vendorstore.ToolCallCount{Name: fmt.Sprintf("tool%03d", i), Calls: int64(1 + i%3)})
	}
	counts = append(counts, vendorstore.ToolCallCount{Name: "bad name/with path", Calls: 99})
	got := aggregateTools(counts)
	if len(got) != maxTaskTools {
		t.Fatalf("len = %d, want cap %d", len(got), maxTaskTools)
	}
	if got[0].Calls != 3 || got[0].Name != "tool002" {
		t.Fatalf("first = %+v, want the most-called, name-ordered tool", got[0])
	}
	for i := range got {
		if strings.Contains(got[i].Name, "/") {
			t.Fatalf("unsafe tool name %q survived", got[i].Name)
		}
	}
}

func TestTaskNameIsFirstGoalLineBounded(t *testing.T) {
	t.Parallel()
	if got := taskName("  Fix the parser\nsecond line"); got != "Fix the parser" {
		t.Fatalf("taskName = %q", got)
	}
	if got := taskName(strings.Repeat("é", 200)); len([]rune(got)) != maxTaskNameRunes {
		t.Fatalf("name runes = %d, want %d", len([]rune(got)), maxTaskNameRunes)
	}
}

// TestUsageSumsSaturateInsteadOfWrapping covers huge per-task values: totals
// stop at math.MaxInt64 and never turn negative.
func TestUsageSumsSaturateInsteadOfWrapping(t *testing.T) {
	t.Parallel()
	big := UsageView{InputTokens: math.MaxInt64 - 1, OutputTokens: math.MaxInt64, CachedTokens: math.MaxInt64, CostMinor: math.MaxInt64 - 5, Currency: usageCurrency}
	nodes := []TaskNodeView{{Usage: big, Vendor: VendorClaude}, {Usage: big, Vendor: VendorClaude}}
	got := sumUsage(nodes)
	if got.InputTokens != math.MaxInt64 || got.OutputTokens != math.MaxInt64 || got.CachedTokens != math.MaxInt64 || got.CostMinor != math.MaxInt64 {
		t.Fatalf("saturated total = %+v, want every field at MaxInt64", got)
	}
	if cost, _ := accountCost(nodes, VendorClaude, vendor.DefaultAccountID); cost != math.MaxInt64 {
		t.Fatalf("account cost = %d, want MaxInt64", cost)
	}
}
