package app

import (
	"encoding/json"
	"flag"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"unicode"
	"unicode/utf8"
)

// The vectors core/crates/approvalcard reads: what this host draws for a set of
// requests, how it classifies commands and how it sees every code point.
var _ = flag.Bool("update-card-parity", false, "rewrite the approval card vectors the Rust port reads")

const cardParityFile = "../../core/crates/approvalcard/testdata/parity.json"

type cardVector struct {
	Name string                 `json:"name"`
	View PendingInteractionView `json:"view"`
	Card ApprovalCard           `json:"card"`
}

type commandVector struct {
	Command string `json:"command"`
	Level   string `json:"level"`
}

type cardParity struct {
	Cards    []cardVector    `json:"cards"`
	Commands []commandVector `json:"commands"`
	Paths    []commandVector `json:"paths"`
	// Ranges of code points, inclusive, over all of Unicode.
	Escaped [][2]rune `json:"escaped"`
	RTL     [][2]rune `json:"rtl"`
	// Letter ranges with the script group the spoofing check counts them as.
	Scripts [][3]rune `json:"scripts"`
}

func parityRanges(match func(rune) bool) [][2]rune {
	var out [][2]rune
	for r := rune(0); r <= unicode.MaxRune; r++ {
		if !utf8.ValidRune(r) || !match(r) {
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

func parityScripts() [][3]rune {
	var out [][3]rune
	for r := rune(0x80); r <= unicode.MaxRune; r++ {
		group := rune(tokenLetterScript(r))
		if group == rune(scriptNone) || isRTL(r) || isCombiningOverlay(r) {
			continue
		}
		if n := len(out); n > 0 && out[n-1][1] == r-1 && out[n-1][2] == group {
			out[n-1][1] = r
			continue
		}
		out = append(out, [3]rune{r, r, group})
	}
	return out
}

// The requests, commands and paths the vectors are made from.
const cardCasesFile = "testdata/rust_card_cases.json"

type cardCases struct {
	Views    map[string]PendingInteractionView `json:"views"`
	Commands []string                          `json:"commands"`
	Paths    []string                          `json:"paths"`
}

func TestApprovalCardVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := cardParity{Escaped: parityRanges(needsEscape), RTL: parityRanges(isRTL), Scripts: parityScripts()}
	var cases cardCases
	readRustCases(t, cardCasesFile, &cases)
	for _, name := range slices.Sorted(maps.Keys(cases.Views)) {
		view := cases.Views[name]
		got.Cards = append(got.Cards, cardVector{Name: name, View: view, Card: BuildApprovalCard(&view)})
	}
	for _, command := range cases.Commands {
		got.Commands = append(got.Commands, commandVector{Command: command, Level: classifyCommandRisk(command)})
	}
	for _, path := range cases.Paths {
		got.Paths = append(got.Paths, commandVector{Command: path, Level: classifyPathRisk(path)})
	}
	checkRustVectors(t, cardParityFile, "update-card-parity", got)
}

func readRustCases(t *testing.T, file string, into any) {
	t.Helper()
	raw, err := os.ReadFile(filepath.Clean(file))
	if err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(raw, into); err != nil {
		t.Fatal(err)
	}
}

// checkRustVectors compares what this host does with the file the Rust port
// reads, or rewrites that file under the named flag.
func checkRustVectors(t *testing.T, file, update string, got any) {
	t.Helper()
	encoded, err := json.Marshal(got)
	if err != nil {
		t.Fatal(err)
	}
	encoded = append(encoded, '\n')
	if set := flag.Lookup(update); set != nil && set.Value.String() == "true" {
		if writeErr := os.WriteFile(file, encoded, 0o600); writeErr != nil {
			t.Fatal(writeErr)
		}
		return
	}
	want, err := os.ReadFile(filepath.Clean(file))
	if err != nil {
		t.Fatal(err)
	}
	if string(want) != string(encoded) {
		t.Fatalf("%s is stale: run this test with -%s", file, update)
	}
}
