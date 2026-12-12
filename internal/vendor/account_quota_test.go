package vendor

// FUG-128: a complete quota reading (agy's `-p /usage`) replaces the account's
// windows, carries the vendor's group and label as sanitized text, and feeds the
// same gate as every other vendor's windows.

import (
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
)

const (
	statusAllowed = "allowed"
	geminiGroup   = "Gemini Models"
)

func usageWindows(now time.Time, geminiFiveHour float64) *RateLimit {
	reset := now.Add(2 * time.Hour)
	return &RateLimit{Complete: true, Windows: []Window{
		{Name: "g1_b1", Group: geminiGroup, Label: "7d", Utilization: 0.2, ResetsAt: now.Add(48 * time.Hour), Status: statusAllowed},
		{Name: "g1_b2", Group: geminiGroup, Label: "5h", Utilization: geminiFiveHour, ResetsAt: reset, Status: statusAllowed},
		{Name: "g2_b1", Group: "Claude and GPT models", Label: "7d", Utilization: 0.1, ResetsAt: now.Add(48 * time.Hour), Status: statusAllowed},
		{Name: "g2_b2", Group: "Claude and GPT models", Label: "5h", Utilization: 0.1, ResetsAt: reset, Status: statusAllowed},
	}}
}

func TestACompleteReadingReplacesTheWindowsAndKeepsGroupAndLabel(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(accountEpoch())
	a := NewAccounts(clk, []AccountVendor{{Name: vendorAgy, DirectQuota: true}})
	a.ObserveLogin(vendorAgy, LoginActive)
	a.ObserveQuota(vendorAgy, usageWindows(clk.Now(), 0.5))
	got := accountOf(t, a, vendorAgy)
	if len(got.Windows) != 4 || got.Windows[1].Group != geminiGroup || got.Windows[1].Label != "5h" {
		t.Fatalf("windows = %+v, want the four windows with their groups and labels", got.Windows)
	}
	// A later reading with one group gone leaves nothing of the old one behind.
	a.ObserveQuota(vendorAgy, &RateLimit{Complete: true, Windows: usageWindows(clk.Now(), 0.5).Windows[:2]})
	if got = accountOf(t, a, vendorAgy); len(got.Windows) != 2 {
		t.Fatalf("windows = %+v, want the two the latest reading lists", got.Windows)
	}
	// No quota for this login: the windows of an earlier login are gone.
	a.ObserveQuota(vendorAgy, &RateLimit{Complete: true})
	if got = accountOf(t, a, vendorAgy); len(got.Windows) != 0 || !got.QuotaKnown {
		t.Fatalf("account = %+v, want no windows", got)
	}
}

func TestAnIncrementalObservationStillMergesWindows(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(accountEpoch())
	a := newTestAccounts(clk)
	a.ObserveQuota("claude", &RateLimit{Windows: []Window{{Name: fiveHour, Utilization: 0.3}}})
	a.ObserveQuota("claude", &RateLimit{Windows: []Window{{Name: "one_day", Utilization: 0.4}}})
	if got := accountOf(t, a, "claude"); len(got.Windows) != 2 {
		t.Fatalf("windows = %+v, want both windows kept", got.Windows)
	}
}

func TestVendorDisplayTextOfAWindowIsSanitizedAndCapped(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(accountEpoch())
	a := NewAccounts(clk, []AccountVendor{{Name: vendorAgy, DirectQuota: true}})
	a.ObserveQuota(vendorAgy, &RateLimit{Complete: true, Windows: []Window{{
		Name: "g1_b1", Utilization: 0.1,
		Group: "Gem\x1b[31mini\u202e  Mo\u200bdels\n" + strings.Repeat("x", 500), Label: strings.Repeat("é", 100),
	}}})
	w := accountOf(t, a, vendorAgy).Windows[0]
	if strings.ContainsAny(w.Group, "\x1b\u202e\u200b\n") || len([]rune(w.Group)) != MaxQuotaGroupRunes || !strings.HasPrefix(w.Group, "Gem[31mini Models xxx") {
		t.Fatalf("group = %q, want one plain line capped at %d runes", w.Group, MaxQuotaGroupRunes)
	}
	if len([]rune(w.Label)) != MaxQuotaLabelRunes {
		t.Fatalf("label has %d runes, want the cap %d", len([]rune(w.Label)), MaxQuotaLabelRunes)
	}
}

// Most constraining bucket: the gate blocks the vendor when any window of any
// group is at the threshold with a reset still ahead, and reopens when that
// window's reset passes.
func TestTheGateBlocksOnTheMostConstrainingBucketOfAnyGroup(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(accountEpoch())
	a := NewAccounts(clk, []AccountVendor{{Name: vendorAgy, DirectQuota: true}})
	a.ObserveLogin(vendorAgy, LoginActive)
	a.ObserveQuota(vendorAgy, usageWindows(clk.Now(), 0.84))
	if !a.QuotaAllows(vendorAgy) {
		t.Fatal("QuotaAllows = false with every bucket under the threshold")
	}
	a.ObserveQuota(vendorAgy, usageWindows(clk.Now(), QuotaGateThreshold))
	if a.QuotaAllows(vendorAgy) {
		t.Fatal("QuotaAllows = true with one bucket at the threshold")
	}
	if got := NextQuotaReset(a.Snapshot(), clk.Now()); !got.Equal(clk.Now().Add(2 * time.Hour)) {
		t.Fatalf("next reset = %v, want the blocking bucket's reset", got)
	}
	clk.Advance(3 * time.Hour)
	if !a.QuotaAllows(vendorAgy) {
		t.Fatal("QuotaAllows = false after the blocking bucket reset")
	}
}

func TestAnExhaustedBucketPausesTheAccountUntilItsReset(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(accountEpoch())
	a := NewAccounts(clk, []AccountVendor{{Name: vendorAgy, DirectQuota: true}})
	a.ObserveLogin(vendorAgy, LoginActive)
	limit := usageWindows(clk.Now(), 1)
	limit.Windows[1].Status = quotaStatusRejected
	a.ObserveQuota(vendorAgy, limit)
	got := accountOf(t, a, vendorAgy)
	if got.State != AccountPaused || !got.PausedUntil.Equal(clk.Now().Add(2*time.Hour)) {
		t.Fatalf("account = %+v, want paused until the exhausted bucket resets", got)
	}
}

func TestSanitizeQuotaText(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct {
		in   string
		max  int
		want string
	}{
		"one line":           {geminiGroup, 40, geminiGroup},
		"collapses space":    {"  Claude \t and\n GPT  ", 40, "Claude and GPT"},
		"drops controls":     {"a\x00b\x1bc", 40, "abc"},
		"drops bidi and zwj": {"w\u202ex\u200dy\u2066z", 40, "wxyz"},
		"drops invalid utf8": {"a\xffb", 40, "ab"},
		"keeps non latin":    {"Mô hình Gemini", 40, "Mô hình Gemini"},
		"cuts at the cap":    {"abcdefghij", 4, "abcd"},
		"no trailing space":  {"abc def", 4, "abc"},
		"blank":              {"\n\t ", 10, ""},
	} {
		if got := SanitizeQuotaText(tc.in, tc.max); got != tc.want {
			t.Errorf("%s: SanitizeQuotaText(%q, %d) = %q, want %q", name, tc.in, tc.max, got, tc.want)
		}
	}
}
