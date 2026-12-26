package workspacememory

import (
	"encoding/json"
	"flag"
	"io/fs"
	"os"
	"strconv"
	"testing"
	"unicode"
)

// The vectors core/crates/memory replays (FUG-627): the Go store runs a script
// and this file records what it stored, ranked, packed, exported and classified.
var _ = flag.Bool("update-memory-parity", false, "rewrite the memory vectors the Rust port reads")

const rustParityDir = "../../core/crates/memory/testdata/"

// checkRustVector compares value with the committed file, or rewrites it.
func checkRustVector(t *testing.T, name string, value any) {
	t.Helper()
	encoded, err := json.MarshalIndent(value, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	encoded = append(encoded, '\n')
	if f := flag.Lookup("update-memory-parity"); f != nil && f.Value.String() == "true" {
		if writeErr := os.WriteFile(rustParityDir+name, encoded, 0o600); writeErr != nil {
			t.Fatal(writeErr)
		}
		return
	}
	want, err := fs.ReadFile(os.DirFS(rustParityDir), name)
	if err != nil {
		t.Fatal(err)
	}
	if string(want) != string(encoded) {
		t.Fatalf("%s is stale: run this test with -update-memory-parity", name)
	}
}

// runeRanges lists the code points of a predicate as inclusive ranges.
func runeRanges(is func(rune) bool) [][2]rune {
	var out [][2]rune
	for r := rune(0); r <= unicode.MaxRune; r++ {
		if !is(r) {
			continue
		}
		if n := len(out); n > 0 && out[n-1][1] == r-1 {
			out[n-1][1] = r
			continue
		}
		out = append(out, [2]rune{r, r})
	}
	return out
}

// Over the unit budget under the race detector: seven predicates over every code
// point.
func TestUnicodeTablesForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	var lowered [][2]rune
	for r := rune(0); r <= unicode.MaxRune; r++ {
		if low := unicode.ToLower(r); low != r {
			lowered = append(lowered, [2]rune{r, low})
		}
	}
	checkRustVector(t, "unicode.json", map[string]any{
		"letter": runeRanges(unicode.IsLetter),
		"digit":  runeRanges(unicode.IsDigit),
		"lower":  runeRanges(unicode.IsLower),
		"upper":  runeRanges(unicode.IsUpper),
		"space":  runeRanges(unicode.IsSpace),
		"print":  runeRanges(strconv.IsPrint),
		"to":     lowered,
	})
}
