package snapshot

// The snapshot engine is ported to core/crates/snapshot. The vectors written
// here are what the port is held to: the same steps on a work tree give the same
// trees, skips, changes and added lines. A change of behaviour shows as a stale
// file. Linux only: some names are not UTF-8.

import (
	"bytes"
	"cmp"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"testing"
)

var _ = flag.Bool("update-rust-parity", false, "rewrite the vectors of the Rust snapshot crate")

const (
	rustParityFile = "../../core/crates/snapshot/testdata/parity.json"
	parityLineMax  = 256
	opWrite        = "write"
	opDelete       = "delete"
	opExec         = "exec"
	opFill         = "fill"
	opLine         = "line"
	opLink         = "link"
	opMany         = "many"
	opRepo         = "repo"
)

type parityOp struct {
	Op    string `json:"op"`
	Path  []byte `json:"path"`
	Data  []byte `json:"data,omitempty"`
	Count int    `json:"count,omitempty"`
}

type paritySkip struct {
	Path   []byte `json:"path"`
	Reason string `json:"reason"`
	Bytes  int64  `json:"bytes"`
}

type parityChange struct {
	Path    []byte `json:"path"`
	Kind    string `json:"kind"`
	Mode    string `json:"mode"`
	Added   int    `json:"added"`
	Removed int    `json:"removed"`
}

type parityLine struct {
	Path   []byte `json:"path"`
	Number int    `json:"number"`
	Text   []byte `json:"text,omitempty"`
	Len    int    `json:"len"`
	Sum    string `json:"sum,omitempty"`
}

type parityStep struct {
	Ops       []parityOp     `json:"ops"`
	Tree      string         `json:"tree"`
	Skipped   []paritySkip   `json:"skipped"`
	Changes   []parityChange `json:"changes"`
	Lines     []parityLine   `json:"lines"`
	Bytes     int64          `json:"bytes"`
	Binary    int            `json:"binary"`
	Truncated bool           `json:"truncated"`
}

type parityScenario struct {
	Name  string       `json:"name"`
	Steps []parityStep `json:"steps"`
}

func put(path, data string) parityOp {
	return parityOp{Op: opWrite, Path: []byte(path), Data: []byte(data)}
}

func del(path string) parityOp { return parityOp{Op: opDelete, Path: []byte(path)} }

func many(prefix, salt string, count int) parityOp {
	return parityOp{Op: opMany, Path: []byte(prefix), Data: []byte(salt), Count: count}
}

func steps(ops ...[]parityOp) []parityStep {
	out := make([]parityStep, 0, len(ops))
	for _, set := range ops {
		out = append(out, parityStep{Ops: set})
	}
	return out
}

func parityScenarios() []parityScenario {
	headers := "+++ b\n--- a\n@@ -1 +1 @@\ndiff --git x x\nBinary files a and b differ\n\\ No newline at end of file\n"
	return []parityScenario{
		{Name: "edits", Steps: steps(
			[]parityOp{put("a.txt", "one\ntwo\nthree\n"), put("sub/dir/b.txt", "b\n"), put("run.sh", "#!/bin/sh\n"), put("bin", "\x00\x01\x02"), put("crlf.txt", "a\r\nb\r\n"), put("nonl", "x")},
			[]parityOp{put("a.txt", "one\n2\nthree\nfour\n"), del("sub/dir/b.txt"), {Op: opExec, Path: []byte("run.sh")}, put("bin", "\x00\x03"), put("crlf.txt", "a\nb\r\n"), put("nonl", "x\ny"), put("new.txt", "n\n"), put("empty", "")},
			[]parityOp{},
			[]parityOp{put("headers.txt", headers), put("a.txt", "++x\n-y\n@@z\n")},
		)},
		{Name: "names", Steps: steps(
			[]parityOp{put("plain", "1\n")},
			[]parityOp{put("with space", "s\n"), put("ünïcode/é.txt", "u\n"), put(`quo"te`, "q\n"), put(`back\slash`, "b\n"), put("tab\tname", "t\n"), put("new\nline", "n\n"), put(`"leading`, "l\n"), put("-dash", "d\n"), put(":colon", "c\n"), put("ctl\x01", "c\n"), put("latin1-\xe9", "e\n")},
			[]parityOp{put("with space", "s2\n"), put("new\nline", "n2\n"), del("latin1-\xe9"), put("ctl\x01", "c2\n")},
		)},
		// No rule of the second step covers a file of the first: there the port drops it (ADR 0014).
		{Name: "ignored", Steps: steps(
			[]parityOp{put(".gitignore", "*.log\n/private/\n!keep.log\n"), put("a.log", "l\n"), put("keep.log", "k\n"), put("private/s", "s\n"), put("node_modules/x.js", "x\n"), put("src/build", "a file named build\n"), put("src/.DS_Store", "d\n"), put("target/o", "o\n"), put("src/main.rs", "fn main() {}\n")},
			[]parityOp{put("a.log", "l2\n"), put("node_modules/y.js", "y\n"), put("src/main.rs", "fn main() { }\n"), put(".gitignore", "*.log\n!keep.log\n*.tmp\n")},
		)},
		{Name: "replaced", Steps: steps(
			[]parityOp{put("file", "f\n"), put("dir/a", "a\n"), put("dir/b", "b\n"), put("toLink", "t\n"), {Op: opLink, Path: []byte("link"), Data: []byte("file")}, {Op: opLink, Path: []byte("outside"), Data: []byte("/etc/hostname")}},
			[]parityOp{del("file"), put("file/inner", "i\n"), del("dir"), put("dir", "now a file\n"), del("toLink"), {Op: opLink, Path: []byte("toLink"), Data: []byte("dir")}, del("link"), put("link", "now a file\n")},
			[]parityOp{del("file"), put("file", "f\n"), {Op: opLink, Path: []byte("dangling"), Data: []byte("nowhere")}, del("outside"), {Op: opLink, Path: []byte("outside"), Data: []byte("/etc/passwd")}},
		)},
		{Name: "nested and large", Steps: steps(
			[]parityOp{{Op: opRepo, Path: []byte("vendor/lib")}, put("vendor/lib/code", "c\n"), put("ok", "ok\n"), {Op: opFill, Path: []byte("huge"), Count: (10 << 20) + 1}, {Op: opFill, Path: []byte("limit"), Count: 10 << 20}},
			[]parityOp{put("vendor/lib/code", "changed\n"), put("ok", "ok2\n")},
			[]parityOp{put("huge", "small now\n"), {Op: opFill, Path: []byte("limit"), Count: (10 << 20) + 5}},
		)},
		{Name: "many", Steps: steps(
			[]parityOp{many("gen", "one", 300)},
			[]parityOp{put("gen/d0/f0", "changed\n"), del("gen/d1/f1"), put("extra", "e\n")},
			[]parityOp{many("more", "two", 400), put("gen/d2/f2", "again\n"), del("gen/d3"), {Op: opLink, Path: []byte("more-link"), Data: []byte("gen")}, {Op: opRepo, Path: []byte("more/nested")}, {Op: opFill, Path: []byte("more/huge"), Count: (10 << 20) + 1}},
			[]parityOp{del("gen")},
		)},
		{Name: "long lines", Steps: steps(
			[]parityOp{put("a", "a\n")},
			[]parityOp{{Op: opLine, Path: []byte("long"), Count: (1 << 20) + 100}, put("z", "after the long line\n")},
		)},
		{Name: "emptied", Steps: steps(
			[]parityOp{},
			[]parityOp{put("only", "o\n")},
			[]parityOp{del("only")},
		)},
	}
}

func applyParityOp(t *testing.T, root string, op parityOp) {
	t.Helper()
	full := filepath.Join(root, string(op.Path))
	if op.Op == opMany {
		for i := range op.Count {
			name := filepath.Join(full, "d"+strconv.Itoa(i%7), "f"+strconv.Itoa(i))
			writeParityFile(t, name, fmt.Appendf(nil, "%s %d\n", op.Data, i))
		}
		return
	}
	var err error
	switch op.Op {
	case opWrite:
		writeParityFile(t, full, op.Data)
	case opFill:
		writeParityFile(t, full, bytes.Repeat([]byte("a"), op.Count))
	case opLine:
		writeParityFile(t, full, append(bytes.Repeat([]byte("x"), op.Count), '\n'))
	case opDelete:
		err = os.RemoveAll(full)
	case opExec:
		err = makeExecutable(root, string(op.Path))
	case opLink:
		err = os.Symlink(string(op.Data), full)
	case opRepo:
		if err = os.MkdirAll(full, 0o750); err == nil {
			cmd := exec.CommandContext(context.Background(), "git", "init", "-q", "--template=")
			cmd.Dir = full
			err = cmd.Run()
		}
	}
	if err != nil {
		t.Fatal(err)
	}
}

// makeExecutable sets the mode through a root, which keeps the path inside the work tree.
func makeExecutable(dir, rel string) (err error) {
	root, err := os.OpenRoot(dir)
	if err != nil {
		return fmt.Errorf("open the work tree: %w", err)
	}
	defer func() { err = errors.Join(err, root.Close()) }()
	if err = root.Chmod(rel, 0o700); err != nil {
		return fmt.Errorf("make the file executable: %w", err)
	}
	return nil
}

func writeParityFile(t *testing.T, path string, data []byte) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o750); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, data, 0o600); err != nil {
		t.Fatal(err)
	}
}

func parityLines(t *testing.T, repo *Repo, from, to string, step *parityStep) {
	t.Helper()
	step.Lines = []parityLine{}
	scan, err := repo.AddedLines(context.Background(), from, to, 20<<20, func(line *AddedLine) {
		out := parityLine{Path: []byte(line.Path), Number: line.Number, Len: len(line.Text)}
		if len(line.Text) <= parityLineMax {
			out.Text = bytes.Clone(line.Text)
		} else {
			sum := sha256.Sum256(line.Text)
			out.Sum = hex.EncodeToString(sum[:])
		}
		step.Lines = append(step.Lines, out)
	})
	if err != nil {
		t.Fatal(err)
	}
	step.Bytes, step.Binary, step.Truncated = scan.Bytes, scan.Binary, scan.Truncated
}

func runParityScenario(t *testing.T, scenario *parityScenario) {
	t.Helper()
	_, repo := testEngine(t, Limits{})
	previous := ""
	for i := range scenario.Steps {
		step := &scenario.Steps[i]
		for _, op := range step.Ops {
			applyParityOp(t, repo.WorkTree(), op)
		}
		taken := snap(t, repo, "cp"+strconv.Itoa(i), SlotBefore)
		step.Tree = taken.Tree
		step.Skipped = []paritySkip{}
		for _, skip := range taken.Skipped {
			step.Skipped = append(step.Skipped, paritySkip{Path: []byte(skip.Path), Reason: string(skip.Reason), Bytes: skip.Bytes})
		}
		slices.SortFunc(step.Skipped, func(a, b paritySkip) int {
			return cmp.Or(bytes.Compare(a.Path, b.Path), cmp.Compare(a.Reason, b.Reason))
		})
		step.Changes, step.Lines = []parityChange{}, []parityLine{}
		if previous != "" {
			changes, err := repo.Diff(context.Background(), previous, taken.Tree)
			if err != nil {
				t.Fatal(err)
			}
			for _, c := range changes {
				step.Changes = append(step.Changes, parityChange{Path: []byte(c.Path), Kind: string(c.Kind), Mode: c.Mode, Added: c.Added, Removed: c.Removed})
			}
			parityLines(t, repo, previous, taken.Tree, step)
		}
		previous = taken.Tree
	}
}

func TestRustParityVectorsAreCurrent(t *testing.T) {
	// The vectors are of the behaviour with no configuration of the user's.
	t.Setenv("HOME", t.TempDir())
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("GIT_CONFIG_GLOBAL", os.DevNull)
	scenarios := parityScenarios()
	for i := range scenarios {
		runParityScenario(t, &scenarios[i])
	}
	got, err := json.MarshalIndent(scenarios, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	got = append(got, '\n')
	if f := flag.Lookup("update-rust-parity"); f != nil && f.Value.String() == "true" {
		if writeErr := os.WriteFile(rustParityFile, got, 0o600); writeErr != nil {
			t.Fatal(writeErr)
		}
		return
	}
	want, err := os.ReadFile(rustParityFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatal("core/crates/snapshot/testdata/parity.json is stale; run this test with -update-rust-parity")
	}
}
