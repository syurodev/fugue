package transcript

import (
	"regexp"
	"strconv"
	"strings"
)

// File references in message text (GPUI G.8, FUG-395): which text names a file, with the line or range it
// points at, and how a user's @mention reads. This only decides what looks like a path; whether the path
// exists and may be read is the workspace's call (ReadLocalFile). A path found here is untrusted data.

const (
	pathSegment   = `[\w.@+()\[\]-]+`
	pathExtension = `\.[A-Za-z0-9]{1,10}`
	bareFileName  = `[\w-][\w.-]{0,59}\.[A-Za-z]{1,6}`
	// A path with a directory part (relative, "./", "../", "~/" or absolute) ending in a file with an
	// extension, or a bare file name.
	pathPattern = `(?:(?:~|\.{1,2})?/)?(?:` + pathSegment + `/)+` + pathSegment + pathExtension + `|` + bareFileName
	// maxFileRefText bounds the code span that is read as a file reference.
	maxFileRefText = 512
)

var (
	fileRefPattern = regexp.MustCompile(`^(` + pathPattern + `)(?::(\d+)(?:-(\d+)|:\d+)?)?$`)
	lineSpecRegexp = regexp.MustCompile(`^(\d+)(?:-(\d+))?$`)
	// notAFile is a dotted word that is not a file: a Latin abbreviation.
	notAFile       = regexp.MustCompile(`(?i)^(?:e\.g|i\.e|etc|vs|a\.k\.a)$`)
	mentionPattern = regexp.MustCompile(`(^|\s)@([^\s@]+)`)
	mentionPath    = regexp.MustCompile(`^(?:~/|\.{0,2}/)?[\w.@+()\[\]-]+(?:/[\w.@+()\[\]-]*)*$`)
	trailingPunct  = regexp.MustCompile(`[.,;:!?)\]}'"]+$`)
	mentionLine    = regexp.MustCompile(`^(.*?)(?::(\d+(?:-\d+)?))?$`)
	fileExtension  = regexp.MustCompile(`\.[A-Za-z0-9]{1,10}$`)
)

// FileRef is a file named in text, with the line (and the end of a range) it points at; 0 is none.
type FileRef struct {
	Path          string
	Line, LineEnd int64
	// Folder is set on an @mention that ends in a slash.
	Folder bool
}

// parseLineSpec reads "270" or "270-285"; an inverted range keeps its first line only.
func parseLineSpec(spec string) (line, lineEnd int64) {
	match := lineSpecRegexp.FindStringSubmatch(spec)
	if match == nil {
		return 0, 0
	}
	line, err := strconv.ParseInt(match[1], 10, 64)
	if err != nil {
		return 0, 0
	}
	// An absent or unreadable end is 0, which is no range.
	end, err := strconv.ParseInt(match[2], 10, 64)
	if err != nil {
		end = 0
	}
	if end > line {
		return line, end
	}
	return line, 0
}

// ParseFileRef reads a code span that names a file, as "path" with an optional ":line", ":start-end" or
// ":line:column". It is false for any other code.
func ParseFileRef(code string) (FileRef, bool) {
	text := strings.TrimSpace(code)
	if strings.Contains(text, "://") || len(text) > maxFileRefText {
		return FileRef{}, false
	}
	match := fileRefPattern.FindStringSubmatch(text)
	if match == nil || notAFile.MatchString(match[1]) {
		return FileRef{}, false
	}
	ref := FileRef{Path: match[1]}
	if match[2] != "" {
		lines := match[2]
		if match[3] != "" {
			lines += "-" + match[3]
		}
		ref.Line, ref.LineEnd = parseLineSpec(lines)
	}
	return ref, true
}

// mentionAt reads one word after an "@": a file or a folder, never a person ("@alice") or a URL.
func mentionAt(word string) (FileRef, bool) {
	withoutDot := trailingPunct.ReplaceAllString(word, "")
	match := mentionLine.FindStringSubmatch(withoutDot)
	body := withoutDot
	if match != nil {
		body = match[1]
	}
	if body == "" || strings.Contains(body, "://") || !mentionPath.MatchString(body) {
		return FileRef{}, false
	}
	folder := strings.HasSuffix(body, "/")
	path := strings.TrimSuffix(body, "/")
	// A path has a directory part or an extension.
	if path == "" || (!folder && !strings.Contains(path, "/") && !fileExtension.MatchString(path)) {
		return FileRef{}, false
	}
	ref := FileRef{Path: path, Folder: folder}
	if match != nil {
		ref.Line, ref.LineEnd = parseLineSpec(match[2])
	}
	return ref, true
}

// Mention is an @path in a user's message: its byte range in the text (the "@" included) and what it names.
type Mention struct {
	Start, End int
	FileRef
}

// FindMentions finds the @path mentions of text. "@" counts only at the start of a word, so an e-mail
// address stays text, and a word without a directory part or extension is not a file. At most limit are
// returned; more is true when the text held others.
func FindMentions(text string, limit int) (found []Mention, more bool) {
	if !strings.Contains(text, "@") {
		return nil, false
	}
	for _, m := range mentionPattern.FindAllStringSubmatchIndex(text, -1) {
		word := text[m[4]:m[5]]
		ref, ok := mentionAt(word)
		if !ok {
			continue
		}
		if len(found) >= limit {
			return found, true
		}
		start := m[4] - 1
		end := m[4] + len(trailingPunct.ReplaceAllString(word, ""))
		found = append(found, Mention{Start: start, End: end, FileRef: ref})
	}
	return found, false
}
