package app

// Benchmarks of the rows projection's refresh cost (FUG-397). Run them with
//
//	go run ./cmd/fuguegate exclusive -- go test -run '^$' -bench 'TranscriptRows|TranscriptSubagent' -benchmem ./internal/app
//
// Each one reads a session built once, so the numbers are the steady cost of the read a client repeats on
// every event: the window read, the view decode (served from the cache after the first read), the
// projection.

import (
	"encoding/json"
	"fmt"
	"path/filepath"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/testutil/migrateddb"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const benchSession = "bench"

// benchRows holds a service over a store with one session of prepared turns.
type benchRows struct {
	service *Transcripts
	store   *vendorstore.Store
	last    int64
}

func closeBench(b *testing.B, err error) {
	b.Helper()
	if err != nil {
		b.Error(err)
	}
}

func newBenchRows(b *testing.B) *benchRows {
	b.Helper()
	clk := clock.NewFake(time.Date(2026, 11, 8, 0, 0, 0, 0, time.UTC))
	db, err := storage.Open(b.Context(), migrateddb.Write(b, filepath.Join(b.TempDir(), "bench.db")))
	if err != nil {
		b.Fatal(err)
	}
	b.Cleanup(func() { closeBench(b, db.Close()) })
	v := cheapvault.Unlocked(b)
	store, err := vendorstore.New(b.Context(), db, v, clk, nil)
	if err != nil {
		b.Fatal(err)
	}
	b.Cleanup(func() { closeBench(b, store.Close()) })
	service, err := NewTranscripts(b.Context(), TranscriptDeps{Store: store, Hub: NewEventHub(testIncarn), Vault: v, Clock: clk})
	if err != nil {
		b.Fatal(err)
	}
	b.Cleanup(func() { closeBench(b, service.Close()) })
	if err = store.CreateSession(b.Context(), &vendorstore.Session{ID: benchSession, Vendor: "v", AccountID: "a", Role: "r", State: vendorstore.StateRunning}); err != nil {
		b.Fatal(err)
	}
	return &benchRows{service: service, store: store, last: 1}
}

// addTurn stores one turn of items in one batch.
func (r *benchRows) addTurn(b *testing.B, turn string, items []transcript.Item) {
	b.Helper()
	events := make([]*vendorstore.Event, 0, len(items)+1)
	events = append(events, &vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: turn, State: vendorstore.StateRunning})
	for i := range items {
		content, err := json.Marshal(items[i].Content)
		if err != nil {
			b.Fatal(err)
		}
		events = append(events, &vendorstore.Event{
			Type: vendorstore.TranscriptItemRecorded,
			Item: &vendorstore.Item{ID: items[i].ID, TurnID: turn, Kind: string(items[i].Kind), Metadata: storeMetadata(items[i].Metadata), Content: content},
		})
	}
	last, err := r.store.AppendBatch(b.Context(), benchSession, r.last, events)
	if err != nil {
		b.Fatal(err)
	}
	r.last = last
}

// mixedTurn is a user message, tool calls, thoughts, two subagent runs with steps, and an answer.
func mixedTurn(turn string, size int) []transcript.Item {
	items := []transcript.Item{userItem(turn + "-user")}
	for i := range size - 2 {
		id := fmt.Sprintf("%s-%d", turn, i)
		switch {
		case i%20 == 0:
			items = append(items, subagentRunItem(id, "task-"+id))
		case i%20 < 6:
			base := i - i%20
			items = append(items, nestedTool(id, fmt.Sprintf("task-%s-%d", turn, base)))
		case i%7 == 0:
			items = append(items, thoughtItem(id, "thinking about the next step"))
		default:
			item := toolItem(id)
			item.Content = transcript.ToolCallContent{Title: "ls -la", Input: rowsCommand, Output: "total 48\ndrwxr-xr-x 5 user user 4096 file.go\n"}
			items = append(items, item)
		}
	}
	return append(items, assistantItem(turn+"-answer", "done"))
}

func benchSession3000(b *testing.B) *benchRows {
	b.Helper()
	r := newBenchRows(b)
	for n := range 30 {
		r.addTurn(b, fmt.Sprintf("t%02d", n), mixedTurn(fmt.Sprintf("t%02d", n), 100))
	}
	return r
}

// BenchmarkTranscriptRowsRefresh3000 refreshes a window of 3000 mixed items, the cap.
func BenchmarkTranscriptRowsRefresh3000(b *testing.B) {
	r := benchSession3000(b)
	oldest, err := r.store.TranscriptAfter(b.Context(), benchSession, 0, 1)
	if err != nil {
		b.Fatal(err)
	}
	from := seqOf(oldest[0].Sequence)
	b.ReportAllocs()
	b.ResetTimer()
	for range b.N {
		result, rowsErr := r.service.TranscriptRows(b.Context(), TranscriptRowsParams{Session: benchSession, From: from})
		if rowsErr != nil || len(result.Items) < 2900 {
			b.Fatalf("items %d: %v", len(result.Items), rowsErr)
		}
	}
}

// BenchmarkTranscriptRowsTail is the usual refresh: the newest page of a long session.
func BenchmarkTranscriptRowsTail(b *testing.B) {
	r := benchSession3000(b)
	b.ReportAllocs()
	b.ResetTimer()
	for range b.N {
		if _, err := r.service.TranscriptRows(b.Context(), TranscriptRowsParams{Session: benchSession}); err != nil {
			b.Fatal(err)
		}
	}
}

// BenchmarkTranscriptRowsFromLongTurn reads from the newest item of a turn of 2500 items: the walk that
// finds the turn's start is the cost (N4).
func BenchmarkTranscriptRowsFromLongTurn(b *testing.B) {
	r := newBenchRows(b)
	r.addTurn(b, "short", mixedTurn("short", 20))
	r.addTurn(b, "long", mixedTurn("long", 2500))
	newest, err := r.store.Transcript(b.Context(), benchSession, 0, 1)
	if err != nil {
		b.Fatal(err)
	}
	from := seqOf(newest[0].Sequence)
	b.ReportAllocs()
	b.ResetTimer()
	for range b.N {
		if _, err = r.service.TranscriptRows(b.Context(), TranscriptRowsParams{Session: benchSession, From: from}); err != nil {
			b.Fatal(err)
		}
	}
}

// BenchmarkTranscriptSubagents lists the runs of a session of 3000 items.
func BenchmarkTranscriptSubagents(b *testing.B) {
	r := benchSession3000(b)
	b.ReportAllocs()
	b.ResetTimer()
	for range b.N {
		view, err := r.service.TranscriptSubagentsFor(b.Context(), string(KindApp), benchSession, 0)
		if err != nil || len(view.Runs) == 0 {
			b.Fatalf("runs %d: %v", len(view.Runs), err)
		}
	}
}

// BenchmarkTranscriptSubagentRun reads the transcript of one run of that session.
func BenchmarkTranscriptSubagentRun(b *testing.B) {
	r := benchSession3000(b)
	b.ReportAllocs()
	b.ResetTimer()
	for range b.N {
		if _, err := r.service.TranscriptSubagentRowsFor(b.Context(), string(KindApp), &TranscriptSubagentRowsParams{Session: benchSession, Run: "t10-40"}); err != nil {
			b.Fatal(err)
		}
	}
}
