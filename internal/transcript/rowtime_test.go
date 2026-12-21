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
		if m.TimeLabel != "14:32" || m.TimeFull != "Dec 6, 2026, 14:32" || m.CopyLabel != "Copy markdown" || m.CopiedLabel != "Copied" {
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

func TestCopyLabelsAreClearedWhenThereIsNothingToCopy(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	streaming := messageItem(b, AssistantMessage, "partial", func(i *RowItem) { i.Streaming = true })
	empty := messageItem(b, AssistantMessage, "", nil)
	deferred := messageItem(b, UserMessage, "text", nil)
	p := Project([]RowItem{deferred, streaming, empty}, ProjectOptions{TextBudget: 1})
	for name, id := range map[string]string{"streaming": streaming.ID, "empty": empty.ID} {
		if m := p.Messages[id]; m.CopyLabel != "" || m.CopiedLabel != "" {
			t.Errorf("%s keeps copy labels: %+v", name, m)
		}
	}
	if m := p.Messages[deferred.ID]; !m.TextDeferred || m.CopyLabel != "" || m.CopiedLabel != "" {
		t.Errorf("a deferred text keeps copy labels: %+v", m)
	}
}

func TestMessageTimeAcrossADaylightSavingChange(t *testing.T) {
	t.Parallel()
	zone, err := time.LoadLocation("America/New_York")
	if err != nil {
		t.Skipf("no tz data: %v", err)
	}
	for _, c := range []struct {
		at          time.Time
		label, full string
	}{
		{time.Date(2026, 3, 8, 6, 59, 0, 0, time.UTC), "01:59", "Mar 8, 2026, 01:59"},
		{time.Date(2026, 3, 8, 7, 0, 0, 0, time.UTC), "03:00", "Mar 8, 2026, 03:00"},
		{time.Date(2026, 11, 1, 5, 30, 0, 0, time.UTC), "01:30", "Nov 1, 2026, 01:30"},
		{time.Date(2026, 11, 1, 6, 30, 0, 0, time.UTC), "01:30", "Nov 1, 2026, 01:30"},
	} {
		if label, full := messageTimes(c.at, zone); label != c.label || full != c.full {
			t.Errorf("%s = %q, %q; want %q, %q", c.at, label, full, c.label, c.full)
		}
	}
}

func TestACompactionUpdateNeverPrecedesItsStart(t *testing.T) {
	t.Parallel()
	started := time.Date(2026, 12, 6, 7, 0, 0, 0, time.UTC)
	item := (&rowBuilderT{}).make("c", Notice, func(i *RowItem) {
		i.Meta.Code, i.View.Text = "status", "compacting"
		i.CreatedAt, i.UpdatedAt = started, started.Add(-time.Minute)
	})
	got := Project([]RowItem{item}, ProjectOptions{}).Specs[item.ID].Detail.Compacted
	if got.UpdatedUnixMillis != got.StartedUnixMillis || got.StartedUnixMillis != started.UnixMilli() {
		t.Errorf("stamps = %d, %d", got.StartedUnixMillis, got.UpdatedUnixMillis)
	}
}

func TestSubagentTranscriptCarriesTheZone(t *testing.T) {
	t.Parallel()
	created := time.Date(2026, 12, 6, 7, 32, 0, 0, time.UTC)
	parent := subagentItem("run", 1, func(i *RowItem) { i.Meta.TaskID, i.Meta.Status = runTask, statusRunning })
	child := sub("c1", AssistantMessage, 1, func(i *RowItem) { i.View.Text, i.CreatedAt = "hi", created })
	view := ExtractSubagents([]RowItem{parent, child}, 0)
	projection, ok := view.SubagentTranscript("run", time.FixedZone("UTC+7", 7*3600))
	if !ok || projection.Messages["c1"].TimeLabel != "14:32" {
		t.Fatalf("subagent message labels: %+v", projection.Messages["c1"])
	}
}
