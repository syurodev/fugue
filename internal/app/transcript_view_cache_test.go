package app

import (
	"fmt"
	"reflect"
	"slices"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

type plainRedactor struct{}

func (plainRedactor) Redact(s string) string { return s }

// bigDiff is a diff of 3000 long lines (about 1 MiB) over three files.
func bigDiff() string {
	var b strings.Builder
	for i := range 3000 {
		switch {
		case i%1000 == 0:
			fmt.Fprintf(&b, "diff --git a/f%d b/f%d\n", i, i)
		case i%2 == 0:
			b.WriteString("+" + strings.Repeat("x", 340) + "\n")
		default:
			b.WriteString("-" + strings.Repeat("y", 340) + "\n")
		}
	}
	return b.String()
}

// ptr is the address of a string's first byte; a string that is a window into another one is inside it.
func ptr(s string) uintptr { return reflect.ValueOf(s).Pointer() }

func inside(part, whole string) bool {
	return part != "" && ptr(part) >= ptr(whole) && ptr(part)+uintptr(len(part)) <= ptr(whole)+uintptr(len(whole))
}

// retained is the bytes of string data a cached view holds; the cache clones, so these are exactly its lengths.
func retained(v *TranscriptView) int {
	n := len(v.Text) + len(v.Title) + len(v.Input) + len(v.Link)
	for i := range v.Files {
		n += len(v.Files[i].Header)
	}
	return n
}

func TestCacheHoldsItsOwnBytesAndAccountsForThem(t *testing.T) {
	t.Parallel()
	diff, text := bigDiff(), strings.Repeat("a", 1<<20)
	tests := []struct {
		name   string
		kind   transcript.ViewKind
		parent string
	}{
		{"a 3000-line diff keeps only file headers", transcript.ViewDiff, diff},
		{"a 1 MiB text is cut to its head", transcript.ViewText, text},
	}
	for _, tt := range tests {
		built := transcript.BuildView(tt.kind, tt.parent, plainRedactor{})
		view := viewFromTranscript(built)
		if inside(view.Text, tt.parent) || slices.ContainsFunc(view.Files, func(f transcript.FileSummary) bool { return inside(f.Header, tt.parent) }) {
			t.Fatalf("%s: the built view still points into its parent value", tt.name)
		}
		cache := newViewCache()
		key := viewKey{session: "s", item: "i", revision: 1}
		cache.put(key, 0, 0, &view)
		cached, _, _ := cache.get(key, 0)
		if held := retained(&cached); cache.bytes < held || cache.bytes > held+1024 {
			t.Fatalf("%s: accounted %d bytes but retained %d", tt.name, cache.bytes, held)
		}
		if len(view.Text) > 0 && ptr(view.Text) == ptr(cached.Text) {
			t.Fatalf("%s: the cache shares the text with its caller", tt.name)
		}
		t.Logf("%s: accounted %d, retained %d, parent %d", tt.name, cache.bytes, retained(&cached), len(tt.parent))
	}
}

func TestCacheClonesHookAndStepsAndExitCode(t *testing.T) {
	t.Parallel()
	code := 3
	view := &TranscriptView{Hook: &TranscriptHook{Name: "n", Event: "e", Outcome: "o"}, Steps: []string{"one"}, ExitCode: &code}
	cache := newViewCache()
	key := viewKey{session: "s", item: "i", revision: 1}
	cache.put(key, 0, 0, view)
	cached, _, _ := cache.get(key, 0)
	if cached.Hook == view.Hook || cached.ExitCode == view.ExitCode {
		t.Fatal("the cache shares a pointer with its caller")
	}
	if cache.bytes <= viewSize(&TranscriptView{}) {
		t.Fatalf("hook and steps are counted, have %d", cache.bytes)
	}
}

func TestAHitAfterTheVaultLockedServesNoContent(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	item := pendingToolCall(testItem, "decrypted output")
	if err := f.service.RecordItem(t.Context(), testSession, 2, &item, nil); err != nil {
		t.Fatal(err)
	}
	if got := storedViewText(t, f); got != "decrypted output" {
		t.Fatalf("warm the cache: %q", got)
	}
	f.service.afterViewGet = f.vault.Lock // the vault locks between the cache lookup and its use
	stored, err := f.store.StoredItemMeta(t.Context(), testSession, testItem)
	if err != nil {
		t.Fatal(err)
	}
	items, err := f.service.rowItems(t.Context(), testSession, []vendorstore.StoredItem{stored})
	if err != nil {
		t.Fatal(err)
	}
	if items[0].View.Text != "" || !items[0].Locked {
		t.Fatalf("a locked vault serves content from the cache: %+v", items[0])
	}
}
