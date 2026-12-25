package app

// The turn diff item, the end-of-turn secret notice, the turn baselines and the
// overlap registry are ported to core/crates/snapshot. The vectors written here
// are what the port is held to; a change of behaviour shows as a stale file.

import (
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/secrets"
	"github.com/syurodev/fugue/internal/snapshot"
	"github.com/syurodev/fugue/internal/transcript"
)

var _ = flag.Bool("update-rust-parity", false, "rewrite the vectors of the Rust snapshot crate")

const rustTurnParityFile = "../../core/crates/snapshot/testdata/turns.json"

type turnChangeVector struct {
	Path    []byte `json:"path"`
	Kind    string `json:"kind"`
	Added   int    `json:"added"`
	Removed int    `json:"removed"`
}

type turnItemVector struct {
	Changes []turnChangeVector `json:"changes"`
	// Extra adds that many one-line files after Changes.
	Extra    int                         `json:"extra"`
	Skipped  int                         `json:"skipped"`
	Metadata transcript.TurnDiffMetadata `json:"metadata"`
	Files    int                         `json:"files"`
	Listed   []transcript.TurnDiffFile   `json:"listed"`
	Left     int                         `json:"left"`
	Content  bool                        `json:"content"`
}

// Value is kept as code points: as text or base64 the made-up values read as keys to a scanner.
type turnMaskVector struct {
	Kind  string `json:"kind"`
	Value []rune `json:"value"`
	Mask  string `json:"mask"`
}

type turnLineVector struct {
	Path   string `json:"path"`
	Number int    `json:"number"`
	Text   []byte `json:"text"`
}

type turnNoticeVector struct {
	Lines []turnLineVector `json:"lines"`
	// Repeat adds the last line that many more times.
	Repeat     int    `json:"repeat"`
	Binary     int    `json:"binary"`
	Truncated  bool   `json:"truncated"`
	Failed     bool   `json:"failed"`
	Findings   int    `json:"findings"`
	Files      int    `json:"files"`
	Incomplete bool   `json:"incomplete"`
	Text       string `json:"text"`
}

type turnBlobVector struct {
	Size     int    `json:"size"`
	Content  []byte `json:"content"`
	TooLarge bool   `json:"tooLarge"`
	Missing  bool   `json:"missing"`
}

type turnStepVector struct {
	Turn    string                    `json:"turn"`
	Changes []turnChangeVector        `json:"changes"`
	Blobs   map[string]turnBlobVector `json:"blobs"`
}

type turnViewVector struct {
	Path    string `json:"path"`
	Status  string `json:"status"`
	Turn    string `json:"turn"`
	Content []byte `json:"content"`
	Existed bool   `json:"existed"`
}

type turnBaselineVector struct {
	Steps []turnStepVector `json:"steps"`
	Views []turnViewVector `json:"views"`
}

type turnOverlapOp struct {
	Op      string `json:"op"`
	Dir     string `json:"dir"`
	Session string `json:"session"`
	Turn    string `json:"turn"`
	Met     bool   `json:"met"`
	Open    int    `json:"open"`
}

type turnVectors struct {
	Items     []turnItemVector     `json:"items"`
	Masks     []turnMaskVector     `json:"masks"`
	Notices   []turnNoticeVector   `json:"notices"`
	Baselines []turnBaselineVector `json:"baselines"`
	Overlaps  []turnOverlapOp      `json:"overlaps"`
}

func turnChanges(in []turnChangeVector) []snapshot.Change {
	out := make([]snapshot.Change, 0, len(in))
	for _, c := range in {
		out = append(out, snapshot.Change{Path: string(c.Path), Kind: snapshot.ChangeKind(c.Kind), Added: c.Added, Removed: c.Removed})
	}
	return out
}

func changeVector(path string, kind snapshot.ChangeKind, added, removed int) turnChangeVector {
	return turnChangeVector{Path: []byte(path), Kind: string(kind), Added: added, Removed: removed}
}

func turnItemVectors() []turnItemVector {
	mixed := []turnChangeVector{
		changeVector("a", snapshot.ChangeAdded, 3, 0),
		changeVector("b", snapshot.ChangeModified, 2, 5),
		changeVector("c", snapshot.ChangeDeleted, 0, 7),
		changeVector("bin", snapshot.ChangeModified, -1, -1),
		changeVector("bad-\xe9\xff-utf8-\xe2\x82", snapshot.ChangeAdded, 1, 0),
	}
	items := []turnItemVector{{}, {Changes: mixed}, {Changes: mixed, Skipped: 2}, {Skipped: 3}, {Extra: maxTurnDiffFiles}, {Changes: mixed, Extra: maxTurnDiffFiles, Skipped: 1}}
	for i := range items {
		v := &items[i]
		changes := turnChanges(v.Changes)
		for n := range v.Extra {
			changes = append(changes, snapshot.Change{Path: fmt.Sprintf("g/%d", n), Kind: snapshot.ChangeAdded, Added: 1})
		}
		metadata, content := turnDiffItemData(&TurnChanges{Files: changes, Skipped: v.Skipped})
		v.Metadata = metadata
		v.Listed = []transcript.TurnDiffFile{}
		if diff, ok := content.(transcript.TurnDiffContent); ok {
			v.Content, v.Files, v.Left = true, len(diff.Files), diff.Skipped
			v.Listed = append(v.Listed, diff.Files[:min(len(diff.Files), 8)]...)
		}
	}
	return items
}

// The values are built at run time so the source holds nothing that reads as a key.
func turnSecretLines() []turnLineVector {
	aws := "AKIA" + strings.Repeat("Z", 4) + "QXJ7MNBVCXZQ"
	github := "ghp_" + strings.Repeat("a1B2", 9)
	private := "-----BEGIN RSA " + "PRIVATE KEY-----"
	return []turnLineVector{
		{Path: "a.env", Number: 1, Text: []byte("AWS_ACCESS_KEY_ID=" + aws)},
		{Path: "a.env", Number: 2, Text: []byte("nothing here")},
		{Path: "src/b.go", Number: 40, Text: []byte("token := \"" + github + "\" // " + aws)},
		{Path: "key.pem", Number: 1, Text: []byte(private)},
		{Path: "bad\xff", Number: 3, Text: []byte("\xff\xfe password=" + "hunter2hunter2\xe9")},
		{Path: "short", Number: 9, Text: []byte("password=" + "ab12cd34")},
		{Path: "uni", Number: 2, Text: []byte("api_key = \"" + "ключключключключ" + "\"")},
	}
}

func turnNoticeVectors() []turnNoticeVector {
	lines := turnSecretLines()
	notices := []turnNoticeVector{
		{Lines: lines},
		{Lines: lines[:1], Binary: 2, Truncated: true},
		{Lines: lines[:1], Failed: true},
		{Lines: lines[:1], Repeat: maxListedFindings + 5},
		{Lines: lines[1:2]},
	}
	for i := range notices {
		v := &notices[i]
		collector := newTurnScanCollector()
		for _, line := range v.Lines {
			collector.visit(&snapshot.AddedLine{Path: line.Path, Number: line.Number, Text: line.Text})
		}
		last := v.Lines[len(v.Lines)-1]
		for range v.Repeat {
			collector.visit(&snapshot.AddedLine{Path: last.Path, Number: last.Number, Text: last.Text})
		}
		result := collector.finish(snapshot.AddedScan{Binary: v.Binary, Truncated: v.Truncated}, v.Failed)
		if result.Total == 0 {
			continue
		}
		v.Findings, v.Files, v.Incomplete, v.Text = result.Total, result.Files, result.Incomplete, possibleSecretText(result)
	}
	return notices
}

func turnMaskVectors() []turnMaskVector {
	values := []string{"", "abcdefghijk", "abcdefghijkl", "abcdefghijklmnop", "éèêëàâäîïôöùûü", "😀😁😂🤣😃😄😅😆😉😊😋😎"}
	kinds := []string{secrets.KindAssigned, secrets.KindPrivateKey}
	out := make([]turnMaskVector, 0, len(values)*len(kinds))
	for _, value := range values {
		for _, kind := range kinds {
			out = append(out, turnMaskVector{Kind: kind, Value: []rune(value), Mask: maskValue(kind, value)})
		}
	}
	return out
}

func turnBlob(v turnBlobVector) snapshot.Blob {
	content := v.Content
	if v.Size > 0 {
		content = bytes.Repeat([]byte("a"), v.Size)
	}
	return snapshot.Blob{Content: content, TooLarge: v.TooLarge, Missing: v.Missing}
}

func turnBaselineSteps() [][]turnStepVector {
	modified := func(path string) turnChangeVector { return changeVector(path, snapshot.ChangeModified, 1, 1) }
	shapes := turnStepVector{Turn: "t1", Changes: []turnChangeVector{
		modified("with-bom"), modified("crlf"), modified("mixed"), modified("binary"), modified("latin1"), modified("large"), modified("gone"),
		changeVector("new", snapshot.ChangeAdded, 1, 0), changeVector("deleted", snapshot.ChangeDeleted, 0, 1), changeVector("image", snapshot.ChangeAdded, -1, -1),
	}, Blobs: map[string]turnBlobVector{
		"with-bom": {Content: []byte("\xef\xbb\xbfone\ntwo\n")},
		"crlf":     {Content: []byte("a\r\nb\r\n")},
		"mixed":    {Content: []byte("a\r\nb\n")},
		"binary":   {Content: []byte("a\x00b")},
		"latin1":   {Content: []byte("caf\xe9")},
		"large":    {TooLarge: true},
		"gone":     {Missing: true},
	}}
	many := turnStepVector{Turn: "t2"}
	for i := range turnBaselineFilesPerTurn + 4 {
		many.Changes = append(many.Changes, changeVector(fmt.Sprintf("n%02d", i), snapshot.ChangeAdded, 1, 0))
	}
	big := func(turn string, names ...string) turnStepVector {
		step := turnStepVector{Turn: turn, Blobs: map[string]turnBlobVector{}}
		for _, name := range names {
			step.Changes = append(step.Changes, modified(name))
			step.Blobs[name] = turnBlobVector{Size: 1 << 20}
		}
		return step
	}
	const full = 5
	files := make([]turnStepVector, 0, full)
	for i := range full {
		step := turnStepVector{Turn: fmt.Sprintf("f%d", i)}
		for n := range turnBaselineFilesPerTurn {
			step.Changes = append(step.Changes, changeVector(fmt.Sprintf("f%d-%02d", i, n), snapshot.ChangeAdded, 1, 0))
		}
		files = append(files, step)
	}
	return [][]turnStepVector{
		{shapes},
		{many, shapes},
		{big("b1", "one", "two", "three"), big("b2", "four", "one"), big("b3", "five", "six")},
		files,
	}
}

func turnBaselineVectors() []turnBaselineVector {
	all := turnBaselineSteps()
	out := make([]turnBaselineVector, 0, len(all))
	for _, steps := range all {
		held := newTurnBaselines()
		var paths []string
		for _, step := range steps {
			changes := TurnChanges{Files: turnChanges(step.Changes)}
			modified, added := baselineCandidates(&changes)
			blobs := map[string]snapshot.Blob{}
			for name, blob := range step.Blobs {
				blobs[name] = turnBlob(blob)
			}
			entries, order := baselineEntries(step.Turn, added, modified, blobs)
			held.put("s", "/w", entries, order)
			for _, change := range step.Changes {
				paths = append(paths, string(change.Path))
			}
		}
		v := turnBaselineVector{Steps: steps}
		manager := &VendorSessions{baselines: held}
		for _, path := range paths {
			view := manager.TurnBaseline("s", filepath.Join("/w", path))
			content := []byte(view.Content)
			if len(content) > 256 {
				content = fmt.Appendf(nil, "%d bytes", len(content))
			}
			v.Views = append(v.Views, turnViewVector{Path: path, Status: view.Status, Turn: view.TurnID, Content: content, Existed: view.FileExisted})
		}
		out = append(out, v)
	}
	return out
}

// A directory inside another is left out: there the port counts them as one (ADR 0014).
func turnOverlapVectors() []turnOverlapOp {
	const opBegin, opEnd, opEndSession = "begin", "end", "endSession"
	ops := []turnOverlapOp{
		{Op: opBegin, Dir: "/w", Session: "a", Turn: "1"},
		{Op: opBegin, Dir: "/w", Session: "a", Turn: "2"},
		{Op: opEnd, Dir: "/w", Session: "a", Turn: "1"},
		{Op: opBegin, Dir: "/w/.", Session: "b", Turn: "1"},
		{Op: opBegin, Dir: "/other", Session: "c", Turn: "1"},
		{Op: opBegin, Dir: "/wsub", Session: "d", Turn: "1"},
		{Op: opEnd, Dir: "/w", Session: "a", Turn: "2"},
		{Op: opEnd, Dir: "/w", Session: "b", Turn: "1"},
		{Op: opEnd, Dir: "/other", Session: "c", Turn: "1"},
		{Op: opBegin, Dir: "/w/sub/..", Session: "a", Turn: "3"},
		{Op: opBegin, Dir: "/w", Session: "b", Turn: "2"},
		{Op: opEndSession, Session: "a"},
		{Op: opEnd, Dir: "/w", Session: "a", Turn: "3"},
		{Op: opEnd, Dir: "/w", Session: "b", Turn: "2"},
		{Op: opEnd, Dir: "/wsub", Session: "d", Turn: "1"},
	}
	registry := newTurnOverlaps()
	for i := range ops {
		op := &ops[i]
		switch op.Op {
		case opBegin:
			registry.begin(op.Dir, op.Session, op.Turn)
		case opEnd:
			op.Met = registry.end(op.Dir, op.Session, op.Turn)
		case opEndSession:
			registry.endSession(op.Session)
		}
		op.Open = registry.openCount()
	}
	return ops
}

func TestRustTurnParityVectorsAreCurrent(t *testing.T) {
	t.Parallel()
	got, err := json.MarshalIndent(turnVectors{
		Items: turnItemVectors(), Masks: turnMaskVectors(), Notices: turnNoticeVectors(),
		Baselines: turnBaselineVectors(), Overlaps: turnOverlapVectors(),
	}, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	got = append(got, '\n')
	if f := flag.Lookup("update-rust-parity"); f != nil && f.Value.String() == "true" {
		if writeErr := os.WriteFile(rustTurnParityFile, got, 0o600); writeErr != nil {
			t.Fatal(writeErr)
		}
		return
	}
	want, err := os.ReadFile(rustTurnParityFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatal("core/crates/snapshot/testdata/turns.json is stale; run this test with -update-rust-parity")
	}
}
