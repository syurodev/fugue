package transcript

import (
	"testing"
	"time"
)

func TestCompactCount(t *testing.T) {
	t.Parallel()
	for count, want := range map[int64]string{0: "", 850: "850", 1234: "1.2k", 2000: "2k", 12_400: "12k", 1_540_000: "1.5M"} {
		if got := compactCount(count); got != want {
			t.Errorf("compactCount(%d) = %q, want %q", count, got, want)
		}
	}
}

func TestTurnMetaLabel(t *testing.T) {
	t.Parallel()
	tests := []struct {
		model  string
		ms, tk int64
		want   string
	}{
		{"claude-opus", 12_000, 1234, "claude-opus · 12s · 1.2k tokens"},
		{"", 4000, 0, "4s"},
		{"gpt", 0, 0, "gpt"},
		{" ", 0, 0, ""},
	}
	for _, tt := range tests {
		if got := turnMetaLabel(tt.model, tt.ms, tt.tk); got != tt.want {
			t.Errorf("turnMetaLabel(%q) = %q, want %q", tt.model, got, tt.want)
		}
	}
}

type footerFixture struct{ user, a1, a2, usage RowItem }

func newFooterFixture(t *testing.T) footerFixture {
	t.Helper()
	at := func(text string) time.Time { return mustTime(t, "2026-12-06T10:00:"+text+"Z") }
	return footerFixture{
		user:  RowItem{ID: "u1", TurnID: "t1", Kind: UserMessage, CreatedAt: at("00"), UpdatedAt: at("00")},
		a1:    RowItem{ID: "a1", TurnID: "t1", Kind: AssistantMessage, Meta: RowMeta{Model: "m1"}, CreatedAt: at("01"), UpdatedAt: at("09")},
		a2:    RowItem{ID: "a2", TurnID: "t1", Kind: AssistantMessage, Meta: RowMeta{Model: "m1"}, CreatedAt: at("10"), UpdatedAt: at("12")},
		usage: RowItem{ID: "us", TurnID: "t1", Kind: Usage, Meta: RowMeta{InputTokens: 1000, OutputTokens: 234}, CreatedAt: at("12"), UpdatedAt: at("12")},
	}
}

func TestFooterIsOnTheLastAssistantMessageOfAFinishedTurn(t *testing.T) {
	t.Parallel()
	f := newFooterFixture(t)
	footers := turnFooters([]RowItem{f.user, f.a1, f.a2, f.usage}, false, nil)
	if len(footers) != 1 || footers["a2"] != "m1 · 12s · 1.2k tokens" {
		t.Fatalf("footers %v", footers)
	}
}

func TestRunningSessionHasNoFooterOnItsNewestTurn(t *testing.T) {
	t.Parallel()
	f := newFooterFixture(t)
	u2 := RowItem{ID: "u2", TurnID: "t2", Kind: UserMessage}
	b1 := RowItem{ID: "b1", TurnID: "t2", Kind: AssistantMessage, Meta: RowMeta{Model: "m2"}}
	footers := turnFooters([]RowItem{f.user, f.a1, u2, b1}, true, nil)
	if _, ok := footers["a1"]; !ok {
		t.Fatal("the older turn lost its footer")
	}
	if _, ok := footers["b1"]; ok {
		t.Fatal("the running turn has a footer")
	}
}

func TestStreamingTurnAndBareTurnHaveNoFooter(t *testing.T) {
	t.Parallel()
	f := newFooterFixture(t)
	streaming := f.a1
	streaming.Streaming = true
	bare := RowItem{ID: "x", TurnID: "t1", Kind: AssistantMessage}
	if len(turnFooters([]RowItem{f.user, streaming}, false, nil)) != 0 || len(turnFooters([]RowItem{f.user, bare}, false, nil)) != 0 {
		t.Fatal("expected no footer")
	}
}

func TestFooterFallsBackToAModelAnotherItemReports(t *testing.T) {
	t.Parallel()
	f := newFooterFixture(t)
	bare := RowItem{ID: "x", TurnID: "t1", Kind: AssistantMessage}
	thought := RowItem{ID: "r", TurnID: "t1", Kind: Reasoning, Meta: RowMeta{Model: "m3"}}
	if got := turnFooters([]RowItem{f.user, bare, thought}, false, nil)["x"]; got != "m3" {
		t.Fatalf("footer %q", got)
	}
}

func TestFooterRidesItsAssistantRowOnly(t *testing.T) {
	t.Parallel()
	f := newFooterFixture(t)
	p := Project([]RowItem{f.a1, f.a2}, &ProjectOptions{})
	if p.Rows[0].Footer != "" || p.Rows[1].Footer != "m1 · 11s" {
		t.Fatalf("rows %+v", p.Rows)
	}
}
