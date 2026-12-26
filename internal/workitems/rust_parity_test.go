package workitems

import (
	"bytes"
	"encoding/json"
	"flag"
	"os"
	"strings"
	"testing"
	"time"
)

// Vectors of the pure rules for core/crates/workitems (FUG-628), and of the
// store in rust_store_parity_test.go.
var updateRustVectors = flag.Bool("update-workitems-parity", false, "rewrite the work item vectors the Rust port reads")

const (
	rustTextFile  = "../../core/crates/workitems/testdata/go_text.json"
	rpSite        = "acme.atlassian.net"
	rpBrowse      = "https://" + rpSite + "/browse/"
	rpHostileText = "x\"y\\z\n\r\t\b\f\x00\x1f\x7f <a&b> \u2028\u2029 Tiếng Việt 🎈"
)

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
	StatusCategory string            `json:"status_category"`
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

func rpBrowseInputs() []string {
	return []string{
		rpBrowse + "AB-1",
		" \u00a0https://ACME.Atlassian.NET/browse/AB-1 \n",
		"HTTPS://" + rpSite + "/browse/AB-1",
		"http://" + rpSite + "/browse/AB-1",
		rpBrowse + "AB-1/",
		"https://" + rpSite + "//browse/AB-1",
		"https://" + rpSite + "/browse//AB-1",
		"https://" + rpSite + ":443/browse/AB-1",
		"https://" + rpSite + ":/browse/AB-1",
		rpBrowse + "AB-1?focused=1#comment",
		rpBrowse + "AB-1#%zz",
		rpBrowse + "AB-1?%zz",
		"https://user:pw@" + rpSite + "/browse/AB-1",
		"https://a b@" + rpSite + "/browse/AB-1",
		rpBrowse + "ab-1",
		rpBrowse + "AB-0",
		rpBrowse + "AB-1%2Fz",
		rpBrowse + "%41B-1",
		"https://" + rpSite + "/browse%2FAB-1",
		"https://" + rpSite + "/jira/browse/AB-1",
		"https:" + rpSite + "/browse/AB-1",
		"https://[::1]/browse/AB-1",
		"https://x%41.example/browse/AB-1",
		"https://x.example./browse/AB-1",
		"https://.x.example/browse/AB-1",
		"https://x\\y.example/browse/AB-1",
		"https://\u0130x.example/browse/AB-1",
		"https://ÉX.example/browse/AB-1",
		"https://127.1/browse/AB-1",
		rpBrowse + "AB-1\x00",
		"",
		"https://",
		"https:///browse/AB-1",
	}
}

func rpHosts() []string {
	return []string{
		rpSite, "localhost", "a_b", "a..b", "-", "127.0.0.1", "Ünicode.example", "a b", "a\tb", ".x", "x.", "x:80",
		"user@x", "[::1]", "[x]", "%41", "x/y", "x?y", "x#y", "x\\y", "x%", "a<b>", "a\"b", "a{b}", "a|b", "a^b", "a`b", "",
	}
}

func rpNames() []string {
	return []string{
		"fugue harness", "Đội Quản Trị Hệ Thống", "my-app_2024 x", "123 456", "7up team", "a 1 b 2 c 3 d 4",
		"日本語 プロジェクト", "日本 abc", "ümlaut über", "  ", "", "Ⅻ roman", "x².y", "İstanbul ıi", "a\u0301b cd",
		"one two three four five six seven", "éclair ýèu ơ ư",
	}
}

func rpDetectInputs() []rpDetectCase {
	sites := []string{rpSite, "Other.Example"}
	return []rpDetectCase{
		{Text: "", Known: []string{"AB"}},
		{Text: "AB-1, AB-2 and CD-3; xAB-4 AB-5x _AB-6 AB-7_ AB-0 ab-8 A-9 ABCDEFGHIJK-1 AB-12345678 AB-1234567", Known: []string{"AB"}},
		{Text: "see " + rpBrowse + "ZZ-1 then ZZ-2 and QQ-3", Sites: sites},
		{Text: "early YY-9 " + rpBrowse + "YY-1", Sites: sites},
		{Text: "https://other.example/browse/OO-1 https://OTHER.example/browse/OO-2x https://no.example/browse/NO-1 NO-2", Known: []string{"NO"}, Sites: sites},
		{Text: "xhttps://" + rpSite + "/browse/AB-1 " + rpBrowse + "AB-2_", Known: []string{"AB"}, Sites: sites},
		{Text: rpBrowse + "AB-1/AB-2?x=AB-3", Known: []string{"AB"}, Sites: sites},
		{Text: "Đ AB-1é éAB-2 AB_C-3 A1-4", Known: []string{"AB", "AB_C", "A1"}},
	}
}

const rpIssue = `{"key":"AB-1","fields":{"summary":"  Fix the login  ","status":{"name":" In Review ","statusCategory":{"key":" Indeterminate "}},"assignee":{"displayName":" Kim "}}}`

func rpFieldsIssue(value string) string {
	return `{"key":"AB-2","names":{"customfield_1":" Sprint ","customfield_2":"Points"},"fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"new"}},"customfield_1":` + value + `,"customfield_2":3}}`
}

func rpBlocks(blocks ...[2]string) string {
	list := make([]mcpTextBlock, 0, len(blocks))
	for _, b := range blocks {
		list = append(list, mcpTextBlock{Type: b[0], Text: b[1]})
	}
	raw, _ := json.Marshal(list) //nolint:errchkjson // two strings per block
	return string(raw)
}

func rpOutputs() []string {
	quoted, _ := json.Marshal(rpHostileText) //nolint:errchkjson // a string
	out := []string{
		rpIssue,
		" \n" + rpIssue + "\t",
		`{"content":` + rpBlocks([2]string{"text", rpIssue}) + `}`,
		rpBlocks([2]string{"image", rpIssue}, [2]string{"text", "Here it is"}, [2]string{"text", "  " + rpIssue}),
		rpBlocks([2]string{"text", "no object"}),
		`{"content":[{"type":"text","text":"plain"}]}`,
		`{"content":[],"key":"AB-1"}`,
		`{"content":"a string","key":"AB-3","fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"done"}}}}`,
		`{"content":null,"key":"AB-3","fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"done"}}}}`,
		`{"content":[null],"key":"AB-3","fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"done"}}}}`,
		`{"content":[{"type":7}],"key":"AB-4","fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"new"}}}}`,
		`[null,{"type":"text","text":` + string(quoted) + `}]`,
		`[{"type":"text"},7]`,
		`[`, `{`, `{"key":"AB-1"`, ``, `   `, `"AB-1"`, `null`,
		`{"key":"ab-1","fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"new"}}}}`,
		`{"key":" AB-5 ","fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"new"}},"assignee":{"displayName":7}}}`,
		`{"key":null,"fields":{"summary":"s"}}`,
		`{"key":"AB-6","fields":{}}`,
		`{"key":"AB-6","fields":null}`,
		`{"key":"AB-6","fields":[]}`,
		`{"key":"AB-6","fields":{"summary":"  ","status":{"name":"n","statusCategory":{"key":"new"}}}}`,
		`{"key":"AB-6","fields":{"summary":7,"status":{"name":"n","statusCategory":{"key":"new"}}}}`,
		`{"key":"AB-6","fields":{"summary":"s"}}`,
		`{"key":"AB-6","fields":{"summary":"s","status":null}}`,
		`{"key":"AB-6","fields":{"summary":"s","status":"Done"}}`,
		`{"key":"AB-6","fields":{"summary":"s","status":{"statusCategory":{"key":"new"}}}}`,
		`{"key":"AB-6","fields":{"summary":"s","status":{"name":"n"}}}`,
		`{"key":"AB-6","fields":{"summary":"s","status":{"name":"n","statusCategory":null}}}`,
		`{"key":"AB-6","fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"other"}}}}`,
		`{"key":"AB-6","fields":{"summary":"s","status":{"name":7,"statusCategory":{"key":"new"}}}}`,
		`{"key":"AB-7","names":{"x":7},"fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"new"}}}}`,
		`{"key":"AB-7","names":[],"fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"new"}}}}`,
		`{"key":"AB-7","names":null,"fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"new"}},"assignee":null}}`,
		`{"key":"AB-7","fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"new"}},"big":1e400}}`,
	}
	for _, value := range []string{
		`"  v  "`, `""`, `0`, `-0`, `-0.0`, `7`, `100000`, `999999`, `1000000`, `1234567.5`, `0.0001`, `0.00001`, `0.1`,
		`1e21`, `-2.5e-7`, `9007199254740993`, `18446744073709551616`, `1.7976931348623157e308`, `true`, `false`, `null`, `[1]`,
		`{"displayName":" D "}`, `{"displayName":"","name":"N"}`, `{"name":7,"value":"V"}`, `{"other":"x"}`, `{}`,
	} {
		out = append(out, rpFieldsIssue(value))
	}
	return out
}

func rpTextVectors() rpText {
	var out rpText
	for _, name := range rpNames() {
		out.Prefixes = append(out.Prefixes, rpNamed{In: name, Out: DefaultKeyPrefix(name), OK: true})
	}
	for _, host := range rpHosts() {
		out.Hosts = append(out.Hosts, rpNamed{In: host, OK: isBareHost(host)})
	}
	for _, key := range []string{"AB-1", "A1_-9", "AB-1234567", "AB-12345678", "ABCDEFGHIJ-1", "ABCDEFGHIJK-1", "A-1", "1A-1", "AB-01", "AB-", "-1", "AB1", "AB-1\n", "AB-1-2", "ÀB-1", "AB-١"} {
		out.JiraKeys = append(out.JiraKeys, rpNamed{In: key, OK: ValidateJiraKey(key) == nil})
	}
	for _, prefix := range []string{"A", "WRK", "A1B2C3", "A1B2C3D", "1A", "a", "", "A_B", "A-B", "Đ"} {
		out.KeyPrefixes = append(out.KeyPrefixes, rpNamed{In: prefix, OK: ValidateKeyPrefix(prefix) == nil})
	}
	for _, in := range rpBrowseInputs() {
		site, key, ok := ParseBrowseURL(in)
		out.Browse = append(out.Browse, rpBrowseCase{In: in, Site: site, Key: key, OK: ok})
	}
	for _, c := range rpDetectInputs() {
		for _, m := range DetectKeys(c.Text, NewKnownProjects(c.Known...), c.Sites) {
			c.Matches = append(c.Matches, rpMatch{Key: m.Key, Project: m.Project, Site: m.Site, Kind: string(m.Kind)})
		}
		out.Detect = append(out.Detect, c)
	}
	configured := []string{"Points", "Sprint", "Absent", " Sprint "}
	for _, output := range rpOutputs() {
		c := rpSnapshotCase{Output: output, Configured: configured}
		key, snap, ok := ParseTranscriptSnapshot(output, configured, time.Unix(0, 0))
		if ok {
			c.OK, c.Key = true, key
			c.Snapshot = &rpParsedView{
				StatusName: snap.StatusName, StatusCategory: string(snap.StatusCategory),
				Title: snap.Title, Assignee: snap.Assignee, Fields: snap.Fields,
			}
		}
		out.Snapshots = append(out.Snapshots, c)
	}
	return out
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

func TestTextVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := rpEncode(t, rpTextVectors())
	if *updateRustVectors {
		if err := os.WriteFile(rustTextFile, got, 0o600); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(rustTextFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		line := 1 + strings.Count(string(got[:rpFirstDifference(got, want)]), "\n")
		t.Fatalf("%s is out of date at line %d: run this test with -update-workitems-parity", rustTextFile, line)
	}
}

func rpFirstDifference(a, b []byte) int {
	n := 0
	for n < len(a) && n < len(b) && a[n] == b[n] {
		n++
	}
	return n
}
