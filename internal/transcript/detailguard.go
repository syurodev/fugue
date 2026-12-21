package transcript

// The bounds of a detail (FUG-547): a tool result under 1 MiB must never cost the host much more than its own
// size. JSON is checked for depth before it is indented, indenting and copies run under a byte budget, and the
// whole response has a backstop. Also the final redaction pass over the display strings.

import (
	"strings"
	"time"
	"unicode/utf8"
)

// The bounds.
const (
	// MaxTableColumns and MaxTableCells bound a table: 200 columns and 100 rows are at most 20,000 cells.
	MaxTableColumns = 200
	MaxTableCells   = MaxTableColumns * MaxTableRows
	// MaxCopyBytes bounds each copy text of a table; MaxIndentBytes the indented text of a JSON value.
	MaxCopyBytes   = 1 << 20
	MaxIndentBytes = 1 << 20
	// MaxNesting bounds how deep a JSON value may nest to be read as structure; a deeper one reads as text.
	MaxNesting = 64
	// MaxResponseBytes is the backstop of one detail, far under the 32 MiB message cap of the link.
	MaxResponseBytes = 8 << 20
	// MaxReasonRunes bounds the danger line of a failed item.
	MaxReasonRunes = 512
)

// jsonDepthWithin is true when no value of the JSON text nests deeper than limit. It reads strings, so a bracket
// inside one does not count, and it never recurses.
func jsonDepthWithin(text string, limit int) bool {
	depth := 0
	inString, escaped := false, false
	for i := range len(text) {
		c := text[i]
		switch {
		case inString:
			switch {
			case escaped:
				escaped = false
			case c == '\\':
				escaped = true
			case c == '"':
				inString = false
			}
		case c == '"':
			inString = true
		case c == '{' || c == '[':
			depth++
			if depth > limit {
				return false
			}
		case c == '}' || c == ']':
			depth--
		}
	}
	return true
}

// indenter writes valid JSON with two-space indents. Empty objects and arrays stay on one line.
type indenter struct {
	out             strings.Builder
	depth           int
	inString, slash bool
}

func (w *indenter) newline() {
	w.out.WriteByte('\n')
	for range w.depth {
		w.out.WriteString("  ")
	}
}

// feed writes the byte at raw[i] and returns the index of the next byte to read.
func (w *indenter) feed(raw string, i int) int {
	c := raw[i]
	if w.inString {
		w.out.WriteByte(c)
		switch {
		case w.slash:
			w.slash = false
		case c == '\\':
			w.slash = true
		case c == '"':
			w.inString = false
		}
		return i + 1
	}
	switch c {
	case '"':
		w.inString = true
		w.out.WriteByte(c)
	case ' ', '\t', '\n', '\r':
	case '{', '[':
		return w.open(raw, i)
	case '}', ']':
		w.depth--
		w.newline()
		w.out.WriteByte(c)
	case ',':
		w.out.WriteByte(c)
		w.newline()
	case ':':
		w.out.WriteString(": ")
	default:
		w.out.WriteByte(c)
	}
	return i + 1
}

func (w *indenter) open(raw string, i int) int {
	w.out.WriteByte(raw[i])
	next := i + 1
	for next < len(raw) && strings.IndexByte(" \t\n\r", raw[next]) >= 0 {
		next++
	}
	if next < len(raw) && (raw[next] == '}' || raw[next] == ']') {
		w.out.WriteByte(raw[next])
		return next + 1
	}
	w.depth++
	w.newline()
	return i + 1
}

// indentJSON re-indents a valid JSON text. It is false, and writes no more, when the result would pass limit.
func indentJSON(raw string, limit int) (string, bool) {
	var w indenter
	for i := 0; i < len(raw); {
		if w.out.Len() > limit {
			return "", false
		}
		i = w.feed(raw, i)
	}
	return w.out.String(), w.out.Len() <= limit
}

// reasonLine is the first non-empty line of the output without escape sequences, at most MaxReasonRunes long.
func reasonLine(text string) string {
	plain, _ := StripANSI(text)
	for line := range strings.SplitSeq(plain, "\n") {
		trimmed := strings.TrimSpace(line)
		if trimmed == "" {
			continue
		}
		if utf8.RuneCountInString(trimmed) <= MaxReasonRunes {
			return trimmed
		}
		runes := []rune(trimmed[:min(len(trimmed), MaxReasonRunes*utf8.UTFMax)])
		return string(runes[:MaxReasonRunes]) + "…"
	}
	return ""
}

// readLabel words how long ago a result arrived, at now: "Read just now", "Read 3 min ago", "Read 2 h ago",
// "Read 5 d ago". It is empty when the time is unknown.
func readLabel(updated, now time.Time) string {
	if updated.IsZero() || now.IsZero() {
		return ""
	}
	age := max(now.Sub(updated), 0)
	switch {
	case age < time.Minute:
		return "Read just now"
	case age < time.Hour:
		return "Read " + itoa(int64(age/time.Minute)) + " min ago"
	case age < 24*time.Hour:
		return "Read " + itoa(int64(age/time.Hour)) + " h ago"
	}
	return "Read " + itoa(int64(age/(24*time.Hour))) + " d ago"
}

// Size is the bytes of text the detail carries, which is what its response costs.
func (d *Detail) Size() int {
	size := len(d.Title) + len(d.Reason) + len(d.LockedNote)
	forEachString(d, func(text string) string {
		size += len(text)
		return text
	})
	return size
}

// redactDetail runs the redactor over every display string of the detail, after the cut.
func redactDetail(d *Detail, redactor Redactor) {
	if redactor == nil {
		return
	}
	d.Title, d.Reason = redactor.Redact(d.Title), redactor.Redact(d.Reason)
	forEachString(d, redactor.Redact)
}

// forEachString replaces each text of the bodies and the input block by what f returns. Terminal spans are
// dropped when f changed the output, because their offsets no longer fit.
func forEachString(d *Detail, f func(string) string) {
	for _, text := range []*DetailText{d.Input, d.Report, d.JSON, d.Text} {
		if text != nil {
			text.Text = f(text.Text)
		}
	}
	if d.Terminal != nil {
		d.Terminal.Command = f(d.Terminal.Command)
		if out := f(d.Terminal.Output); out != d.Terminal.Output {
			d.Terminal.Output, d.Terminal.Spans = out, nil
		}
	}
	if d.Diff != nil {
		eachDiffString(d.Diff, f)
	}
	if d.Entries != nil {
		for i := range d.Entries.Entries {
			d.Entries.Entries[i].Path = f(d.Entries.Entries[i].Path)
		}
	}
	if d.Fetched != nil {
		d.Fetched.URL, d.Fetched.Output = f(d.Fetched.URL), f(d.Fetched.Output)
	}
	eachStructuredString(d, f)
}

func eachDiffString(body *DiffBody, f func(string) string) {
	for i := range body.Files {
		file := &body.Files[i]
		file.Path, file.OldPath = f(file.Path), f(file.OldPath)
		for h := range file.Hunks {
			file.Hunks[h].Header = f(file.Hunks[h].Header)
			for l := range file.Hunks[h].Lines {
				file.Hunks[h].Lines[l].Text = f(file.Hunks[h].Lines[l].Text)
			}
		}
	}
}

func eachStructuredString(d *Detail, f func(string) string) {
	if table := d.Table; table != nil {
		for i := range table.Columns {
			table.Columns[i] = f(table.Columns[i])
		}
		for _, row := range table.Rows {
			for c := range row {
				row[c].Text = f(row[c].Text)
			}
		}
		table.CSV, table.JSON, table.Raw = f(table.CSV), f(table.JSON), f(table.Raw)
	}
	if jira := d.Jira; jira != nil {
		jira.Key, jira.Title, jira.StatusName = f(jira.Key), f(jira.Title), f(jira.StatusName)
	}
	if failure := d.McpError; failure != nil {
		failure.Code, failure.Message = f(failure.Code), f(failure.Message)
		failure.Details, failure.Raw = f(failure.Details), f(failure.Raw)
	}
}
