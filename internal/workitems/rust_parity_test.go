package workitems

import (
	"bytes"
	"encoding/json"
	"flag"
	"io/fs"
	"os"
	"testing"
	"time"
)

// Vectors of the pure rules for core/crates/workitems (FUG-628): Go reads the
// inputs kept there and writes what it answers, which the Rust tests require of
// the port. The vectors of the store are in rust_store_parity_test.go.
const rustVectorDir = "../../core/crates/workitems/testdata/"

var _ = flag.Bool("update-workitems-parity", false, "rewrite the work item vectors the Rust port reads")

func rpUpdating() bool {
	f := flag.Lookup("update-workitems-parity")
	return f != nil && f.Value.String() == "true"
}

type rpInputs struct {
	Prefixes    []string       `json:"prefixes"`
	Hosts       []string       `json:"hosts"`
	JiraKeys    []string       `json:"jira_keys"`
	KeyPrefixes []string       `json:"key_prefixes"`
	Browse      []string       `json:"browse"`
	Detect      []rpDetectCase `json:"detect"`
	Configured  []string       `json:"configured"`
	Outputs     []string       `json:"outputs"`
}

type rpNamed struct {
	In  string `json:"in"`
	Out string `json:"out"`
	OK  bool   `json:"ok"`
}

type rpBrowseCase struct {
	In   string `json:"in"`
	Site string `json:"site"`
	Key  string `json:"key"`
	OK   bool   `json:"ok"`
}

type rpMatch struct {
	Key     string `json:"key"`
	Project string `json:"project"`
	Site    string `json:"site"`
	Kind    string `json:"kind"`
}

type rpDetectCase struct {
	Text    string    `json:"text"`
	Known   []string  `json:"known"`
	Sites   []string  `json:"sites"`
	Matches []rpMatch `json:"matches"`
}

type rpSnapshotCase struct {
	Output     string        `json:"output"`
	Configured []string      `json:"configured"`
	OK         bool          `json:"ok"`
	Key        string        `json:"key"`
	Snapshot   *rpParsedView `json:"snapshot"`
}

type rpParsedView struct {
	StatusName     string            `json:"status_name"`
	StatusCategory StatusCategory    `json:"status_category"`
	Title          string            `json:"title"`
	Assignee       string            `json:"assignee"`
	Fields         map[string]string `json:"fields"`
}

type rpText struct {
	Prefixes    []rpNamed        `json:"prefixes"`
	Hosts       []rpNamed        `json:"hosts"`
	JiraKeys    []rpNamed        `json:"jira_keys"`
	KeyPrefixes []rpNamed        `json:"key_prefixes"`
	Browse      []rpBrowseCase   `json:"browse"`
	Detect      []rpDetectCase   `json:"detect"`
	Snapshots   []rpSnapshotCase `json:"snapshots"`
}

func rpJudge(inputs []string, judge func(string) (string, bool)) []rpNamed {
	out := make([]rpNamed, 0, len(inputs))
	for _, in := range inputs {
		answer, ok := judge(in)
		out = append(out, rpNamed{In: in, Out: answer, OK: ok})
	}
	return out
}

func rpDetections(cases []rpDetectCase) []rpDetectCase {
	out := make([]rpDetectCase, 0, len(cases))
	for _, c := range cases {
		for _, m := range DetectKeys(c.Text, NewKnownProjects(c.Known...), c.Sites) {
			c.Matches = append(c.Matches, rpMatch{Key: m.Key, Project: m.Project, Site: m.Site, Kind: string(m.Kind)})
		}
		out = append(out, c)
	}
	return out
}

func rpSnapshots(outputs, configured []string) []rpSnapshotCase {
	out := make([]rpSnapshotCase, 0, len(outputs))
	for _, output := range outputs {
		c := rpSnapshotCase{Output: output, Configured: configured}
		key, snap, ok := ParseTranscriptSnapshot(output, configured, time.Unix(0, 0))
		if ok {
			c.OK, c.Key = true, key
			c.Snapshot = &rpParsedView{
				StatusName: snap.StatusName, StatusCategory: snap.StatusCategory,
				Title: snap.Title, Assignee: snap.Assignee, Fields: snap.Fields,
			}
		}
		out = append(out, c)
	}
	return out
}

func rpTextVectors(in *rpInputs) rpText {
	browse := make([]rpBrowseCase, 0, len(in.Browse))
	for _, raw := range in.Browse {
		site, key, ok := ParseBrowseURL(raw)
		browse = append(browse, rpBrowseCase{In: raw, Site: site, Key: key, OK: ok})
	}
	return rpText{
		Prefixes:    rpJudge(in.Prefixes, func(name string) (string, bool) { return DefaultKeyPrefix(name), true }),
		Hosts:       rpJudge(in.Hosts, func(host string) (string, bool) { return "", isBareHost(host) }),
		JiraKeys:    rpJudge(in.JiraKeys, func(key string) (string, bool) { return "", ValidateJiraKey(key) == nil }),
		KeyPrefixes: rpJudge(in.KeyPrefixes, func(prefix string) (string, bool) { return "", ValidateKeyPrefix(prefix) == nil }),
		Browse:      browse,
		Detect:      rpDetections(in.Detect),
		Snapshots:   rpSnapshots(in.Outputs, in.Configured),
	}
}

func rpReadFile(t *testing.T, name string) []byte {
	t.Helper()
	raw, err := fs.ReadFile(os.DirFS(rustVectorDir), name)
	if err != nil {
		t.Fatal(err)
	}
	return raw
}

func rpDecode(t *testing.T, name string, into any) {
	t.Helper()
	if err := json.Unmarshal(rpReadFile(t, name), into); err != nil {
		t.Fatal(err)
	}
}

func rpEncode(t *testing.T, value any) []byte {
	t.Helper()
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", " ")
	if err := enc.Encode(value); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

func rpWrite(t *testing.T, name string, value any) {
	t.Helper()
	if err := os.WriteFile(rustVectorDir+name, rpEncode(t, value), 0o600); err != nil {
		t.Fatal(err)
	}
}

func TestTextVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	var in rpInputs
	rpDecode(t, "inputs.json", &in)
	got := rpTextVectors(&in)
	if rpUpdating() {
		rpWrite(t, "go_text.json", got)
		return
	}
	if !bytes.Equal(rpEncode(t, got), rpReadFile(t, "go_text.json")) {
		t.Fatal("go_text.json is out of date: run this test with -update-workitems-parity")
	}
}
