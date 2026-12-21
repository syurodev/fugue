package transcript

import (
	"encoding/json"
	"os"
	"testing"
	"time"
)

func TestFormatDurationFixtureTable(t *testing.T) {
	t.Parallel()
	raw, err := os.ReadFile("testdata/format_duration.json")
	if err != nil {
		t.Fatalf("read fixture: %v", err)
	}
	var fixture struct {
		Cases []struct {
			Millis int64  `json:"millis"`
			Want   string `json:"want"`
		} `json:"cases"`
	}
	if err := json.Unmarshal(raw, &fixture); err != nil || len(fixture.Cases) == 0 {
		t.Fatalf("decode fixture: %v (%d cases)", err, len(fixture.Cases))
	}
	for _, c := range fixture.Cases {
		if got := FormatDuration(c.Millis); got != c.Want {
			t.Errorf("FormatDuration(%d) = %q, want %q", c.Millis, got, c.Want)
		}
	}
}

func TestMessageTimeAndCopyLabels(t *testing.T) {
	t.Parallel()
	created := time.Date(2026, 12, 6, 7, 32, 0, 0, time.UTC)
	zone := time.FixedZone("UTC+7", 7*3600)
	b := &rowBuilderT{}
	stamp := func(i *RowItem) { i.CreatedAt = created }
	user := messageItem(b, UserMessage, "hi", stamp)
	assistant := messageItem(b, AssistantMessage, "hello", stamp)
	locked := messageItem(b, AssistantMessage, "secret", func(i *RowItem) { stamp(i); i.Locked = true })
	unknown := messageItem(b, UserMessage, "no time", nil)
	tool := b.bash("t1")
	tool.CreatedAt = created
	p := Project([]RowItem{user, assistant, locked, unknown, tool}, ProjectOptions{Zone: zone})

	for _, id := range []string{user.ID, assistant.ID} {
		m := p.Messages[id]
		if m.TimeLabel != "14:32" || m.TimeFull != "Dec 6, 2026, 2:32 PM" || m.CopyLabel != "Copy markdown" || m.CopiedLabel != "Copied" {
			t.Errorf("message %s: %+v", id, m)
		}
	}
	if m := p.Messages[locked.ID]; m.TimeLabel != "14:32" || m.CopyLabel != "" || m.CopiedLabel != "" {
		t.Errorf("a locked message keeps its time and has nothing to copy: %+v", m)
	}
	if m := p.Messages[unknown.ID]; m.TimeLabel != "" || m.TimeFull != "" || m.CopyLabel == "" {
		t.Errorf("an unknown time has no label: %+v", m)
	}
	if _, ok := p.Messages[tool.ID]; ok {
		t.Error("a tool call carries no message labels")
	}
	utc := Project([]RowItem{user}, ProjectOptions{})
	if got := utc.Messages[user.ID].TimeLabel; got != "07:32" {
		t.Errorf("a nil zone is UTC: %q", got)
	}
}

func TestCompactedCarriesItsStartAndLastUpdate(t *testing.T) {
	t.Parallel()
	started := time.Date(2026, 12, 6, 7, 0, 0, 0, time.UTC)
	updated := started.Add(5 * time.Second)
	b := &rowBuilderT{}
	item := b.make("c", Notice, func(i *RowItem) {
		i.Meta.Code, i.View.Text = "status", "compacting"
		i.CreatedAt, i.UpdatedAt = started, updated
	})
	got := Project([]RowItem{item}, ProjectOptions{}).Specs[item.ID].Detail.Compacted
	if got == nil || got.Phase != compactionRunning {
		t.Fatalf("a running compaction: %+v", got)
	}
	if got.StartedUnixMillis != started.UnixMilli() || got.UpdatedUnixMillis != updated.UnixMilli() {
		t.Errorf("stamps = %d, %d", got.StartedUnixMillis, got.UpdatedUnixMillis)
	}
	item.CreatedAt, item.UpdatedAt = time.Time{}, time.Time{}
	if got := Project([]RowItem{item}, ProjectOptions{}).Specs[item.ID].Detail.Compacted; got.StartedUnixMillis != 0 || got.UpdatedUnixMillis != 0 {
		t.Errorf("unknown stamps stay zero: %+v", got)
	}
}
