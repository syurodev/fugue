package shellrules

import (
	"bytes"
	"crypto/sha256"
	"encoding/json"
	"flag"
	"os"
	"strings"
	"testing"
)

// The Rust port (core/crates/shellrules) is held to this package in both
// directions. parityFile is what this package decides: the port must ask
// wherever it asks and may allow only what it allows. rustFile is what the port
// decides for the same and more lines, held to this package here.
const (
	parityFile = "../../core/crates/shellrules/testdata/parity.json"
	rustFile   = "../../core/crates/shellrules/testdata/rust.json"
)

var _ = flag.Bool("update-parity", false, "rewrite the shell rule vectors the Rust port reads")

type parityVector struct {
	Line    string `json:"line"`
	Ask     bool   `json:"ask"`
	Rule    string `json:"rule"`
	Allowed bool   `json:"allowed"`
	// Exact lines are read the same way by both, rule included.
	Exact bool `json:"exact,omitempty"`
}

type parityFileContent struct {
	Roots   []string       `json:"roots"`
	Ask     []string       `json:"ask"`
	Allow   []string       `json:"allow"`
	Vectors []parityVector `json:"vectors"`
}

// portLines is the corpus the vectors are made of.
type portLines struct {
	Ask    []string `json:"ask"`
	Allow  []string `json:"allow"`
	Exact  []string `json:"exact"` // nothing the port reads more strictly
	Strict []string `json:"strict"`
	Atoms  []string `json:"atoms"` // of the random lines
}

func readPortLines(t *testing.T) *portLines {
	t.Helper()
	raw, err := os.ReadFile("testdata/port_lines.json")
	if err != nil {
		t.Fatalf("read: %v", err)
	}
	var lines portLines
	if err := json.Unmarshal(raw, &lines); err != nil {
		t.Fatalf("decode: %v", err)
	}
	return &lines
}

func parityOptions(lines *portLines) parityFileContent {
	return parityFileContent{Roots: []string{testWorkspaceRoot}, Ask: lines.Ask, Allow: lines.Allow}
}

func (c *parityFileContent) options() *Options {
	return &Options{WorkspaceRoots: c.Roots, ShellAsk: c.Ask, ShellAllow: c.Allow}
}

// randomLines are the same on every run: a seeded hash picks the atoms.
func randomLines(atoms []string, n int) []string {
	draw, state := 0, sha256.Sum256([]byte("FUG-624"))
	next := func(limit int) int {
		if draw == len(state) {
			state, draw = sha256.Sum256(state[:]), 0
		}
		draw += 2
		return (int(state[draw-2])<<8 | int(state[draw-1])) % limit
	}
	out := make([]string, n)
	for i := range out {
		var b strings.Builder
		for range 1 + next(8) {
			b.WriteString(atoms[next(len(atoms))])
			if next(4) != 0 {
				b.WriteByte(' ')
			}
		}
		out[i] = b.String()
	}
	return out
}

func parityContent(lines *portLines) parityFileContent {
	content := parityOptions(lines)
	opts := content.options()
	add := func(lines []string, exact bool) {
		for _, line := range lines {
			v := Inspect(line, opts)
			content.Vectors = append(content.Vectors, parityVector{
				Line: line, Ask: v.Ask, Rule: v.MatchedRule, Allowed: IsAllowed(line, opts), Exact: exact,
			})
		}
	}
	add(append(lines.Exact, strings.Repeat("a", MaxCommandLength+1)), true)
	add(lines.Strict, false)
	add(randomLines(lines.Atoms, 3000), false)
	return content
}

func TestParityVectorsAreCurrent(t *testing.T) {
	t.Parallel()
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", " ")
	if err := enc.Encode(parityContent(readPortLines(t))); err != nil {
		t.Fatalf("encode: %v", err)
	}
	if f := flag.Lookup("update-parity"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(parityFile, buf.Bytes(), 0o600); err != nil {
			t.Fatalf("write: %v", err)
		}
	}
	current, err := os.ReadFile(parityFile)
	if err != nil {
		t.Fatalf("read: %v", err)
	}
	if !bytes.Equal(current, buf.Bytes()) {
		t.Fatal("the vectors the Rust port reads are stale: run this test with -update-parity")
	}
}

func TestRustPortIsNeverLooser(t *testing.T) {
	t.Parallel()
	raw, err := os.ReadFile(rustFile)
	if err != nil {
		t.Fatalf("read: %v", err)
	}
	var port []parityVector
	if err := json.Unmarshal(raw, &port); err != nil {
		t.Fatalf("decode: %v", err)
	}
	if len(port) < 3000 {
		t.Fatalf("only %d vectors", len(port))
	}
	options := parityOptions(readPortLines(t))
	opts := options.options()
	for _, v := range port {
		if !v.Ask && Inspect(v.Line, opts).Ask {
			t.Errorf("the port does not ask about %q", v.Line)
		}
		if v.Allowed && !IsAllowed(v.Line, opts) {
			t.Errorf("the port allows %q", v.Line)
		}
	}
}
