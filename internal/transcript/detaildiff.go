package transcript

import (
	"regexp"
	"strconv"
	"strings"
)

// The unified diff of an opened edit row (FUG-547): files, hunks and lines with their old and new numbers,
// read from the diff text a vendor stored. It is a port of the renderer's reader with two improvements: a hunk
// header's counts say where the hunk ends, so a content line that starts with "++" or "--" is content, and a
// diff of several files is split per file. The text is untrusted data; nothing here follows a path.

// DiffLineKind is how a diff line changed the file.
type DiffLineKind uint8

// Diff line kinds.
const (
	DiffContext DiffLineKind = iota + 1
	DiffAdd
	DiffDel
)

// DiffLine is one line of a hunk without its leading marker. OldLine and NewLine are 1-based; 0 is none.
type DiffLine struct {
	Kind             DiffLineKind
	Text             string
	OldLine, NewLine int
}

// DiffHunk is one "@@ -a,b +c,d @@" block. A diff without hunk headers has one hunk with an empty Header.
type DiffHunk struct {
	Header             string
	OldStart, NewStart int
	Lines              []DiffLine
}

// DiffFile is one file of a diff. OldPath is set only when the file was renamed.
type DiffFile struct {
	Path, OldPath  string
	Added, Removed int
	Hunks          []DiffHunk
}

var hunkHeader = regexp.MustCompile(`^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@`)

type diffReader struct {
	files []DiffFile
	file  *DiffFile
	hunk  *DiffHunk
	// oldLeft and newLeft are the lines the open hunk still owes, by its header's counts.
	oldLeft, newLeft int
	oldLine, newLine int
	// pendingOld is the path of a "---" line and renameFrom the one of a "rename from" line, until "+++" names the file.
	pendingOld, renameFrom string
	expectPlus             bool
	// loose is true while the open hunk has no header: every changed line is read, with no numbers.
	loose bool
}

func (r *diffReader) startFile() {
	r.files = append(r.files, DiffFile{})
	r.file = &r.files[len(r.files)-1]
	r.hunk, r.oldLeft, r.newLeft, r.loose = nil, 0, 0, false
}

// ParseUnifiedDiff reads a unified diff. fallbackPath names the file of a diff that carries no header of its
// own. It returns no file when the text holds no hunk and no changed line.
func ParseUnifiedDiff(text, fallbackPath string) []DiffFile {
	r := &diffReader{}
	lines := strings.Split(strings.TrimSuffix(text, "\n"), "\n")
	for i, raw := range lines {
		next := ""
		if i+1 < len(lines) {
			next = lines[i+1]
		}
		r.line(strings.TrimSuffix(raw, "\r"), next)
	}
	var out []DiffFile
	for i := range r.files {
		if len(r.files[i].Hunks) > 0 {
			if r.files[i].Path == "" {
				r.files[i].Path = fallbackPath
			}
			out = append(out, r.files[i])
		}
	}
	return out
}

func (r *diffReader) line(raw, next string) {
	if (r.oldLeft > 0 || r.newLeft > 0) && r.content(raw) {
		return
	}
	if m := hunkHeader.FindStringSubmatch(raw); m != nil {
		r.openHunk(raw, m)
		return
	}
	if r.header(raw, next) {
		return
	}
	r.loosely(raw)
}

// loosely reads a diff without hunk headers: every +/- line is a change, and once one was read a context line
// is too.
func (r *diffReader) loosely(raw string) {
	if raw == "" || (r.hunk != nil && !r.loose) {
		return
	}
	if raw[0] == '+' || raw[0] == '-' || (r.loose && raw[0] == ' ') {
		r.ensureHunk()
		r.contentLine(raw)
	}
}

// content reads a line inside a hunk. A "\ No newline" marker is dropped. It is false when the line cannot be
// content (an empty trailing line or text outside the markers), which ends the hunk early.
func (r *diffReader) content(raw string) bool {
	if strings.HasPrefix(raw, `\`) {
		return true
	}
	if raw == "" {
		// Some tools strip the trailing space of an empty context line.
		r.contentLine(" ")
		return true
	}
	switch raw[0] {
	case '+', '-', ' ':
		r.contentLine(raw)
		return true
	}
	r.oldLeft, r.newLeft = 0, 0
	return false
}

func (r *diffReader) contentLine(raw string) {
	line := DiffLine{Text: raw[1:]}
	switch raw[0] {
	case '+':
		line.Kind, line.NewLine = DiffAdd, r.newLine
		r.newLine++
		r.newLeft--
		r.file.Added++
	case '-':
		line.Kind, line.OldLine = DiffDel, r.oldLine
		r.oldLine++
		r.oldLeft--
		r.file.Removed++
	default:
		line.Kind, line.OldLine, line.NewLine = DiffContext, r.oldLine, r.newLine
		r.oldLine++
		r.newLine++
		r.oldLeft--
		r.newLeft--
	}
	// A hunk that outruns its header's counts goes on, until a real header, as a header the count got wrong.
	r.loose = r.loose || (r.oldLeft <= 0 && r.newLeft <= 0)
	if r.hunk.Header == "" && r.hunk.OldStart == 0 {
		// A headerless hunk has no numbers.
		line.OldLine, line.NewLine = 0, 0
	}
	r.hunk.Lines = append(r.hunk.Lines, line)
}

func (r *diffReader) ensureHunk() {
	if r.file == nil {
		r.startFile()
	}
	if r.hunk == nil {
		r.file.Hunks = append(r.file.Hunks, DiffHunk{})
		r.hunk = &r.file.Hunks[len(r.file.Hunks)-1]
		// Counts are unknown: keep reading changed lines until a header ends the block.
		r.oldLeft, r.newLeft, r.loose = 0, 0, true
	}
}

func (r *diffReader) openHunk(raw string, m []string) {
	if r.file == nil {
		r.startFile()
	}
	oldStart, newStart := atoiClamp(m[1]), atoiClamp(m[3])
	r.oldLeft, r.newLeft, r.loose = countOf(m[2]), countOf(m[4]), false
	r.oldLine, r.newLine = oldStart, newStart
	r.file.Hunks = append(r.file.Hunks, DiffHunk{Header: raw, OldStart: oldStart, NewStart: newStart})
	r.hunk = &r.file.Hunks[len(r.file.Hunks)-1]
}

// header reads the file headers (diff --git, ---, +++, index, rename): they name the file and carry no line. A
// "---" line is a header only when a "+++" line follows it, so a removed line that starts with "--" is not.
func (r *diffReader) header(raw, next string) bool {
	switch {
	case strings.HasPrefix(raw, "diff --git "):
		r.pendingOld, r.renameFrom = "", ""
		r.startFile()
		return true
	case strings.HasPrefix(raw, "--- ") && strings.HasPrefix(next, "+++ "):
		r.pendingOld, r.expectPlus = diffPathOf(raw[4:]), true
		if r.file != nil && len(r.file.Hunks) > 0 {
			// A new file's "---" after hunks: a diff without "diff --git" lines.
			r.startFile()
		}
		return true
	case r.expectPlus && strings.HasPrefix(raw, "+++ "):
		r.expectPlus = false
		r.namePath(diffPathOf(raw[4:]))
		return true
	case strings.HasPrefix(raw, "rename from "):
		r.renameFrom = strings.TrimPrefix(raw, "rename from ")
		return true
	case strings.HasPrefix(raw, "index "), strings.HasPrefix(raw, "new file mode"), strings.HasPrefix(raw, "deleted file mode"),
		strings.HasPrefix(raw, "similarity index"), strings.HasPrefix(raw, "rename to "), strings.HasPrefix(raw, "old mode"), strings.HasPrefix(raw, "new mode"):
		return true
	}
	return false
}

// namePath sets the path of the file the "+++" line names. The old path is set only from a "rename from" line
// or from a "---" path that differs from it, never from the spaces of a "diff --git" line.
func (r *diffReader) namePath(path string) {
	if r.file == nil || len(r.file.Hunks) > 0 {
		r.startFile()
	}
	r.file.Path = path
	if path == "" {
		r.file.Path = r.pendingOld
	}
	switch {
	case r.renameFrom != "":
		r.file.OldPath = r.renameFrom
	case r.pendingOld != "" && path != "" && r.pendingOld != path:
		r.file.OldPath = r.pendingOld
	}
	r.pendingOld, r.renameFrom = "", ""
}

// diffPathOf is the path of a ---/+++ line: the tab-separated timestamp and the a/ or b/ prefix are removed,
// and /dev/null is no path.
func diffPathOf(field string) string {
	path, _, _ := strings.Cut(field, "\t")
	path = strings.TrimSpace(path)
	if path == "/dev/null" {
		return ""
	}
	if strings.HasPrefix(path, "a/") || strings.HasPrefix(path, "b/") {
		return path[2:]
	}
	return path
}

// countOf is a hunk header's line count; an absent one is 1.
func countOf(text string) int {
	if text == "" {
		return 1
	}
	return atoiClamp(text)
}

// atoiClamp reads digits; an unreadable or huge number is capped so a hostile header cannot overflow.
func atoiClamp(text string) int {
	const limit = 1 << 30
	value, err := strconv.Atoi(text)
	if err != nil || value > limit {
		return limit
	}
	return value
}
