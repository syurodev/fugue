package workspace

import (
	"bytes"
	"encoding/json"
	"errors"
	"flag"
	"os"
	"path"
	"path/filepath"
	"testing"

	"github.com/syurodev/fugue/internal/secrets"
)

// The pure rules of this package are ported to core/crates/workspace. The vectors
// written here are what the port is held to; a change of behaviour shows as a
// stale file.
var _ = flag.Bool("update-rust-parity", false, "rewrite the vectors of the Rust workspace crate")

const rustParityFile = "../../core/crates/workspace/testdata/parity.json"

type parityVectors struct {
	Glob     []globVector    `json:"glob"`
	Secret   []boolVector    `json:"secret"`
	Ignore   []ignoreVector  `json:"ignore"`
	Score    []scoreVector   `json:"score"`
	Language [][2]string     `json:"language"`
	Format   []formatVector  `json:"format"`
	Config   []configVector  `json:"config"`
	Patch    []patchVector   `json:"patch"`
	Written  []writtenVector `json:"written"`
}

type globVector struct {
	Pattern string `json:"pattern"`
	Name    string `json:"name"`
	Match   bool   `json:"match"`
	Bad     bool   `json:"bad"`
}

type boolVector struct {
	Text  string `json:"text"`
	Found bool   `json:"found"`
}

type ignoreVector struct {
	Rules   string `json:"rules"`
	Path    string `json:"path"`
	IsDir   bool   `json:"dir"`
	Ignored bool   `json:"ignored"`
}

type scoreVector struct {
	Query string `json:"query"`
	Path  string `json:"path"`
	Score int    `json:"score"`
	Match bool   `json:"match"`
}

type formatVector struct {
	Raw        string `json:"raw"`
	Text       string `json:"text"`
	LineEnding string `json:"ending"`
	BOM        bool   `json:"bom"`
	Final      bool   `json:"final"`
	Edited     string `json:"edited"`
}

type configVector struct {
	Tier  int    `json:"tier"`
	TOML  string `json:"toml"`
	Valid bool   `json:"valid"`
	Model string `json:"model,omitempty"`
	// Where the decoder puts the fault, as ValidateConfig answers it.
	Key    string `json:"key,omitempty"`
	Line   int    `json:"line,omitempty"`
	Column int    `json:"column,omitempty"`
}

func located(v *configVector, err error) configVector {
	var at *Error
	if errors.As(err, &at) {
		v.Key, v.Line, v.Column = at.Key, at.Line, at.Column
	}
	return *v
}

type patchInput struct {
	Key   string `json:"key"`
	Kind  string `json:"kind"`
	Value any    `json:"value,omitempty"`
}

type patchVector struct {
	TOML    string       `json:"toml"`
	Patches []patchInput `json:"patches"`
	Out     string       `json:"out"`
	OK      bool         `json:"ok"`
}

// writtenVector is the fugue.toml of a name and its roots, as a new workspace
// and a change of roots write it.
type writtenVector struct {
	Name  string `json:"name"`
	Roots []Root `json:"roots,omitempty"`
	Out   string `json:"out,omitempty"`
}

func writtenVectors(t *testing.T, in *parityInputs) []writtenVector {
	t.Helper()
	out := make([]writtenVector, 0, len(in.Written))
	for _, c := range in.Written {
		written, err := encodeConfigTOML(c.Name, c.Roots)
		if err != nil {
			t.Fatal(err)
		}
		c.Out = string(written)
		out = append(out, c)
	}
	return out
}

// parityInputs is the corpus the vectors are made of.
type parityInputs struct {
	Patterns    []string        `json:"patterns"`
	Names       []string        `json:"names"`
	Secrets     []string        `json:"secrets"`
	IgnoreRules []string        `json:"ignore_rules"`
	IgnorePaths []string        `json:"ignore_paths"`
	Queries     []string        `json:"queries"`
	ScorePaths  []string        `json:"score_paths"`
	Languages   []string        `json:"languages"`
	Formats     []string        `json:"formats"`
	Workspace   []string        `json:"workspace"`
	Global      []string        `json:"global"`
	Session     []string        `json:"session"`
	Patches     []patchCase     `json:"patches"`
	Written     []writtenVector `json:"written"`
}

type patchCase struct {
	TOML    string       `json:"toml"`
	Patches []patchInput `json:"patches"`
}

func globVectors(in *parityInputs) []globVector {
	out := make([]globVector, 0, len(in.Patterns)*len(in.Names))
	for _, p := range in.Patterns {
		for _, n := range in.Names {
			match, err := path.Match(p, n)
			// path.Match reports a bad pattern only as far as it reads it.
			_, bad := path.Match(p, "")
			out = append(out, globVector{Pattern: p, Name: n, Match: err == nil && match, Bad: bad != nil})
		}
	}
	return out
}

func secretVectors(in *parityInputs) []boolVector {
	out := make([]boolVector, 0, len(in.Secrets))
	for _, text := range in.Secrets {
		out = append(out, boolVector{Text: text, Found: len(secrets.Find(text)) > 0})
	}
	return out
}

func ignoreVectors(in *parityInputs) []ignoreVector {
	out := make([]ignoreVector, 0, 2*len(in.IgnoreRules)*len(in.IgnorePaths))
	for _, r := range in.IgnoreRules {
		stack := ignoreStack{}.with(parseIgnore("", r))
		for _, p := range in.IgnorePaths {
			for _, dir := range []bool{false, true} {
				out = append(out, ignoreVector{Rules: r, Path: p, IsDir: dir, Ignored: stack.ignored(p, dir)})
			}
		}
	}
	return out
}

func scoreVectors(in *parityInputs) []scoreVector {
	out := make([]scoreVector, 0, len(in.Queries)*len(in.ScorePaths))
	for _, q := range in.Queries {
		for _, p := range in.ScorePaths {
			score, ok := scorePath(p, queryTokens(q))
			out = append(out, scoreVector{Query: q, Path: p, Score: score, Match: ok})
		}
	}
	return out
}

func languageVectors(in *parityInputs) [][2]string {
	out := make([][2]string, 0, len(in.Languages))
	for _, p := range in.Languages {
		out = append(out, [2]string{p, LanguageHint(p)})
	}
	return out
}

func formatVectors(in *parityInputs) []formatVector {
	out := make([]formatVector, 0, len(in.Formats))
	for _, raw := range in.Formats {
		text, f := decodeEditable([]byte(raw))
		out = append(out, formatVector{
			Raw: raw, Text: text, LineEnding: f.LineEnding, BOM: f.BOM, Final: f.FinalNewline,
			Edited: string(encodeEditable("x\r\ny\nz", f)),
		})
	}
	return out
}

func configVectors(in *parityInputs) []configVector {
	out := make([]configVector, 0, len(in.Workspace)+len(in.Global)+len(in.Session))
	for _, s := range in.Workspace {
		_, err := decodeTier3TOML("fugue.toml", []byte(s), "")
		out = append(out, located(&configVector{Tier: 3, TOML: s, Valid: err == nil}, err))
	}
	for _, s := range in.Global {
		_, err := decodeTier2TOML("config.toml", []byte(s), "")
		out = append(out, located(&configVector{Tier: 2, TOML: s, Valid: err == nil}, err))
	}
	for _, s := range in.Session {
		cfg, err := decodeTier4TOML("session.toml", []byte(s))
		out = append(out, located(&configVector{Tier: 4, TOML: s, Valid: err == nil, Model: derefStr(cfg.Model)}, err))
	}
	return out
}

func patchValue(t *testing.T, in patchInput) ConfigPatch {
	t.Helper()
	p := ConfigPatch{DottedKey: in.Key, Op: PatchOpSet, Value: in.Value}
	switch in.Kind {
	case "delete":
		p.Op, p.Value = PatchOpDelete, nil
	case "int":
		number, ok := in.Value.(float64)
		if !ok {
			t.Fatalf("%s: not a number", in.Key)
		}
		p.Value = int64(number)
	case "tags":
		var pairs [][2]string
		decodeValue(t, in.Value, &pairs)
		rules := make([]EnvTagRule, 0, len(pairs))
		for _, pair := range pairs {
			rules = append(rules, EnvTagRule{Match: pair[0], Tag: pair[1]})
		}
		p.Value = rules
	default:
		if _, list := in.Value.([]any); list {
			var items []string
			decodeValue(t, in.Value, &items)
			p.Value = items
		}
	}
	return p
}

func decodeValue(t *testing.T, value, into any) {
	t.Helper()
	raw, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(raw, into); err != nil {
		t.Fatal(err)
	}
}

func patchVectors(t *testing.T, in *parityInputs) []patchVector {
	t.Helper()
	out := make([]patchVector, 0, len(in.Patches))
	for _, c := range in.Patches {
		patches := make([]ConfigPatch, len(c.Patches))
		for i, patch := range c.Patches {
			patches[i] = patchValue(t, patch)
		}
		got, err := PatchTOML([]byte(c.TOML), patches)
		out = append(out, patchVector{TOML: c.TOML, Patches: c.Patches, Out: string(got), OK: err == nil})
	}
	return out
}

func readParityInputs(t *testing.T) *parityInputs {
	t.Helper()
	raw, err := os.ReadFile("testdata/port_inputs.json")
	if err != nil {
		t.Fatal(err)
	}
	var in parityInputs
	if err := json.Unmarshal(raw, &in); err != nil {
		t.Fatal(err)
	}
	return &in
}

func TestRustParityVectorsAreCurrent(t *testing.T) {
	t.Parallel()
	in := readParityInputs(t)
	var got bytes.Buffer
	enc := json.NewEncoder(&got)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", " ")
	if err := enc.Encode(parityVectors{
		Glob: globVectors(in), Secret: secretVectors(in), Ignore: ignoreVectors(in), Score: scoreVectors(in),
		Language: languageVectors(in), Format: formatVectors(in), Config: configVectors(in), Patch: patchVectors(t, in),
		Written: writtenVectors(t, in),
	}); err != nil {
		t.Fatal(err)
	}
	if f := flag.Lookup("update-rust-parity"); f != nil && f.Value.String() == "true" {
		if err := os.MkdirAll(filepath.Dir(rustParityFile), 0o750); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(rustParityFile, got.Bytes(), 0o600); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(rustParityFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got.Bytes(), want) {
		t.Fatal("core/crates/workspace/testdata/parity.json is stale; run this test with -update-rust-parity")
	}
}
