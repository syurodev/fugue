package workspacememory

import (
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

type decodedEntry struct {
	Entry     *ImportedEntry `json:"entry"`
	Label     string         `json:"label"`
	Reason    string         `json:"reason"`
	UpdatedMs int64          `json:"updated_ms"`
}

type decodeCase struct {
	Name       string         `json:"name"`
	File       string         `json:"file"`
	Error      string         `json:"error"`
	Workspace  string         `json:"workspace"`
	ExportedMs int64          `json:"exported_ms"`
	Blocks     []decodedEntry `json:"blocks"`
}

const parityFront = "---\nformat: fugue-memory/1\nworkspace: w\nexported_at: \"2026-01-02T03:04:05.25+07:00\"\n---\n"

const parityMeta = "id: a\nkind: fact\nlabel: l\nsummary: s\nauthor: user\nverified: true\nvalidity: valid\n" +
	"updated_at: 2026-01-02T03:04:05Z\nrevision: 2\nbody_bytes: 4\n"

func parityBlock(meta, body string) string {
	return "\n<!-- fugue:entry -->\n## l\n\n```yaml\n" + meta + "```\n" + body + "\n<!-- /fugue:entry -->\n"
}

// decodeFiles are files a person can edit by hand, well or badly.
func decodeFiles() map[string]string {
	good := parityBlock(parityMeta, "body")
	with := func(old, new string) string { return parityFront + parityBlock(strings.Replace(parityMeta, old, new, 1), "body") + good }
	return map[string]string{
		"good":                 parityFront + good,
		"no blocks":            parityFront,
		"blank lines":          parityFront + "\n\n  \n" + good + "\n\n",
		"no frontmatter":       good,
		"unterminated":         "---\nformat: fugue-memory/1\n",
		"ends at marker":       "---\nformat: fugue-memory/1\nexported_at: 2026-01-02T03:04:05Z\n---",
		"only marker":          "---\n---",
		"empty frontmatter":    "---\n  \n---\n",
		"unknown field":        "---\nformat: fugue-memory/1\nexported_at: 2026-01-02T03:04:05Z\nextra: 1\n---\n",
		"wrong version":        "---\nformat: fugue-memory/2\nexported_at: 2026-01-02T03:04:05Z\n---\n",
		"bad time":             "---\nformat: fugue-memory/1\nexported_at: yesterday\n---\n",
		"broken yaml":          "---\nformat: [\n---\n",
		"text outside":         parityFront + "hello\n" + good,
		"text after":           parityFront + good + "hello\n",
		"crlf after close":     parityFront + strings.TrimSuffix(good, "\n") + "\r\n" + good,
		"no close":             parityFront + "\n<!-- fugue:entry -->\n## l\n\n```yaml\n" + parityMeta + "```\nbody\n" + good,
		"no heading":           parityFront + "\n<!-- fugue:entry -->\n```yaml\n" + parityMeta + "```\nbody\n<!-- /fugue:entry -->\n" + good,
		"no fence":             parityFront + "\n<!-- fugue:entry -->\n## l\ntext\n<!-- /fugue:entry -->\n" + good,
		"open fence":           parityFront + "\n<!-- fugue:entry -->\n## l\n```yaml\nid: a\n",
		"many open fences":     parityFront + strings.Repeat("<!-- fugue:entry -->\n## l\n```yaml\n", 5),
		"long body":            with("body_bytes: 4", "body_bytes: 4000"),
		"short body":           with("body_bytes: 4", "body_bytes: 2"),
		"negative body":        with("body_bytes: 4", "body_bytes: -1"),
		"cut character":        parityFront + parityBlock(strings.Replace(parityMeta, "body_bytes: 4", "body_bytes: 1", 1), "é") + good,
		"quoted count":         with("body_bytes: 4", "body_bytes: \"4\""),
		"no body_bytes":        with("body_bytes: 4\n", ""),
		"no verified":          with("verified: true\n", ""),
		"null verified":        with("verified: true", "verified: null"),
		"word verified":        with("verified: true", "verified: \"true\""),
		"unknown meta":         with("revision: 2", "revision: 2\nnew: 1"),
		"repeated key":         with("revision: 2", "revision: 2\nrevision: 3"),
		"bad kind":             with("kind: fact", "kind: other"),
		"bad author":           with("author: user", "author: root"),
		"bad validity":         with("validity: valid", "validity: maybe"),
		"bad updated":          with("updated_at: 2026-01-02T03:04:05Z", "updated_at: 2026-01-02"),
		"no id":                with("id: a", "id: \" \""),
		"number id":            with("id: a", "id: 0x1F"),
		"number label":         with("label: l", "label: 12"),
		"null label":           with("label: l", "label: ~"),
		"quoted null":          with("label: l", "label: 'null'"),
		"folded summary":       with("summary: s", "summary: >-\n  one\n  two"),
		"literal summary":      with("summary: s", "summary: |\n  one"),
		"flow lists":           with("revision: 2", "revision: 2\nkeywords: [a, 'b', 3]\nanchors: [{root: r, path: p}]"),
		"null lists":           with("revision: 2", "revision: 2\nkeywords:\nanchors: ~"),
		"anchor without path":  with("revision: 2", "revision: 2\nanchors:\n  - root: r"),
		"anchor unknown":       with("revision: 2", "revision: 2\nanchors:\n  - root: r\n    path: p\n    mode: 1"),
		"keywords not list":    with("revision: 2", "revision: 2\nkeywords: a"),
		"nested keyword":       with("revision: 2", "revision: 2\nkeywords: [[a]]"),
		"comment":              with("revision: 2", "revision: 2 # note"),
		"empty meta":           parityFront + parityBlock("", "body"),
		"yaml not a map":       parityFront + parityBlock("- a\n", "body"),
	}
}

func TestDecodeVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	files := decodeFiles()
	cases := make([]decodeCase, 0, len(files))
	for _, name := range sortedKeys(files) {
		cases = append(cases, decodeVector(name, files[name]))
	}
	checkRustVector(t, "decode.json", cases)
}

// decodeVector is what the Go decoder makes of one file.
func decodeVector(name, file string) decodeCase {
	c := decodeCase{Name: name, File: file}
	decoded, err := DecodeMemoryFile([]byte(file))
	if err != nil {
		_, c.Error = errcode.Expose(err)
	} else {
		c.Workspace, c.ExportedMs = decoded.Workspace, decoded.ExportedAt.UnixMilli()
	}
	for _, block := range decoded.Blocks {
		item := decodedEntry{Entry: block.Entry, Label: block.RawLabel, Reason: block.RejectReason}
		if block.Entry != nil {
			item.UpdatedMs = block.Entry.UpdatedAt.UnixMilli()
			block.Entry.UpdatedAt = time.Time{}
		}
		c.Blocks = append(c.Blocks, item)
	}
	return c
}
