package transcript

// The parity vectors the Rust port (core/crates/transcript) reads. Every expected value comes from the code of
// this package; the Rust tests compare their own results with them. Rewrite with
// `go tool task test-pkg PKG='./internal/transcript/ -update' RUN=RustPort`.

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"hash/fnv"
	"io/fs"
	"os"
	"strings"
	"testing"
	"unicode/utf8"
)

var _ = flag.Bool("update", false, "rewrite the vectors the Rust port reads")

const (
	rustParityDir = "../../core/crates/transcript/testdata/"
	// rustLongString is the length past which a result is compared as its length and hash.
	rustLongString = 200
)

// rustPrune drops zero values from objects and shortens long strings, on a value decoded from JSON. The Rust
// tests do the same to their own results, so the two compare.
func rustPrune(value any) any {
	switch typed := value.(type) {
	case map[string]any:
		for key, member := range typed {
			if pruned := rustPrune(member); rustZero(pruned) {
				delete(typed, key)
			} else {
				typed[key] = pruned
			}
		}
	case []any:
		for i := range typed {
			typed[i] = rustPrune(typed[i])
		}
	case string:
		if len(typed) > rustLongString {
			hash := fnv.New64a()
			_, _ = hash.Write([]byte(typed))
			return fmt.Sprintf("#%d:%016x", len(typed), hash.Sum64())
		}
	}
	return value
}

func rustZero(value any) bool {
	switch typed := value.(type) {
	case nil:
		return true
	case bool:
		return !typed
	case string:
		return typed == ""
	case json.Number:
		return typed.String() == "0"
	case []any:
		return len(typed) == 0
	case map[string]any:
		return len(typed) == 0
	}
	return false
}

// rustValue is value as the pruned JSON tree of a result.
func rustValue(t *testing.T, value any) any {
	t.Helper()
	raw, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	var tree any
	if err := dec.Decode(&tree); err != nil {
		t.Fatal(err)
	}
	return rustPrune(tree)
}

// rustText is a text input: itself when it is UTF-8, else its bytes in hex.
func rustText(input map[string]any, key, text string) {
	if utf8.ValidString(text) {
		input[key] = text
		return
	}
	input[key+"Hex"] = hex.EncodeToString([]byte(text))
}

// checkRustVectors writes the cases with -update and fails when the committed file differs.
func checkRustVectors(t *testing.T, name string, cases []any) {
	t.Helper()
	var out strings.Builder
	out.WriteString("[\n")
	for i, vector := range cases {
		raw, err := json.Marshal(vector)
		if err != nil {
			t.Fatal(err)
		}
		if i > 0 {
			out.WriteString(",\n")
		}
		out.Write(raw)
	}
	out.WriteString("\n]\n")
	file := rustParityDir + name
	if f := flag.Lookup("update"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(file, []byte(out.String()), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	want, err := fs.ReadFile(os.DirFS(rustParityDir), name)
	if err != nil {
		t.Fatal(err)
	}
	if string(want) != out.String() {
		t.Fatalf("%s is stale: run go tool task test-pkg PKG='./internal/transcript/ -update' RUN=RustPort", file)
	}
}
