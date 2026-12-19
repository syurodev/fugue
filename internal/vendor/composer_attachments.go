package vendor

import (
	"fmt"
	"path"
	"strings"
	"unicode"
)

// The host's answer to "may this file be attached?" before its bytes leave the
// client (vendor-runtime §9.1). It uses the limits CheckAttachments enforces at
// Send, so the up-front check and the send-time check cannot drift.

// AttachmentCandidate is what a client knows about one file before it reads it.
type AttachmentCandidate struct {
	Name      string
	MediaType string
	Size      int64
}

// AttachmentVerdict is the host's reading of one candidate. Name and MediaType
// are the values to send; Err is empty when the file is accepted.
type AttachmentVerdict struct {
	Name      string
	MediaType string
	Kind      AttachmentKind
	Err       string
}

// isTextExtension reports the file extensions the host reads as text when the
// client names no media type.
func isTextExtension(ext string) bool {
	switch ext {
	case "txt", "md", "markdown", "json", "yaml", "yml", "toml", "xml", "csv", "log",
		"ts", "tsx", "js", "jsx", "mjs", "cjs", "go", "py", "rs", "java", "c", "h", "cpp", "hpp",
		"sh", "zsh", "bash", "sql", "css", "html", "proto", "graphql", "diff", "patch":
		return true
	}
	return false
}

// isTextAlias reports the structured-text media types the host reads as text.
func isTextAlias(mt string) bool {
	switch mt {
	case "application/json", "application/xml", "application/javascript",
		"application/typescript", "application/x-yaml", "application/toml":
		return true
	}
	return false
}

// U+200C and U+200D join letters in Persian and Indic scripts and inside emoji
// sequences. They are format characters that do not change text direction, so
// a name keeps them.
const (
	zwnj = '\u200c'
	zwj  = '\u200d'
)

// isInvisibleRune reports a control or format character (the Unicode bidi
// controls and zero-width ones, but not ZWNJ and ZWJ) or a line or paragraph
// separator: text a reader cannot see or that reorders what follows.
func isInvisibleRune(r rune) bool {
	return unicode.IsControl(r) || (unicode.Is(unicode.Cf, r) && r != zwnj && r != zwj) || r == 0x2028 || r == 0x2029
}

// SanitizeAttachmentName keeps the last path element, drops control and
// format characters (the Unicode bidi controls and zero-width ones, but not
// ZWNJ and ZWJ) and the line and paragraph separators, and bounds the result to 100
// code points. A name with nothing left reads "attachment".
func SanitizeAttachmentName(raw string) string {
	if i := strings.LastIndexAny(raw, `\/`); i >= 0 {
		raw = raw[i+1:]
	}
	out := make([]rune, 0, maxAttachmentNameRunes)
	for _, r := range raw {
		if isInvisibleRune(r) {
			continue
		}
		out = append(out, r)
		if len(out) == maxAttachmentNameRunes {
			break
		}
	}
	if name := strings.TrimSpace(string(out)); name != "" {
		return name
	}
	return "attachment"
}

// NormalizeAttachmentMediaType lowercases the media type, drops its parameters,
// maps the structured-text aliases to text/plain, and reads an untyped file as
// text when its extension is a known text one.
func NormalizeAttachmentMediaType(fileName, raw string) string {
	mt, _, _ := strings.Cut(raw, ";")
	mt = strings.ToLower(strings.TrimSpace(mt))
	probe := Attachment{MediaType: mt}
	switch {
	case probe.Kind() != AttachmentUnknown:
		return mt
	case isTextAlias(mt):
		return "text/plain"
	case mt == "" || mt == "application/octet-stream":
		if isTextExtension(strings.ToLower(strings.TrimPrefix(path.Ext(fileName), "."))) {
			return "text/plain"
		}
	}
	return mt
}

// FormatAttachmentSize renders a byte count as B, KB or MB, in the wording of
// the refusal messages.
func FormatAttachmentSize(bytes int64) string {
	switch {
	case bytes < 1<<10:
		return fmt.Sprintf("%d B", bytes)
	case bytes < 1<<20:
		return fmt.Sprintf("%d KB", (bytes+512)>>10)
	default:
		return fmt.Sprintf("%.1f MB", float64(bytes)/float64(1<<20))
	}
}

// CheckAttachmentCandidates judges the files in order. A file accepted counts
// against the limits of the files after it; a refused one does not.
func CheckAttachmentCandidates(files []AttachmentCandidate, c *Capability) []AttachmentVerdict {
	out := make([]AttachmentVerdict, 0, len(files))
	accepted, total := 0, int64(0)
	for _, f := range files {
		name := SanitizeAttachmentName(f.Name)
		v := AttachmentVerdict{Name: name, MediaType: NormalizeAttachmentMediaType(name, f.MediaType)}
		v.Kind = (&Attachment{MediaType: v.MediaType}).Kind()
		v.Err = candidateError(&v, f.Size, accepted, total, c)
		if v.Err == "" {
			accepted++
			total += f.Size
		}
		out = append(out, v)
	}
	return out
}

func candidateError(v *AttachmentVerdict, size int64, accepted int, total int64, c *Capability) string {
	switch {
	case accepted >= MaxAttachments:
		return fmt.Sprintf("You can attach at most %d files per prompt.", MaxAttachments)
	case size <= 0:
		return quoted(v.Name) + " is empty."
	case v.Kind == AttachmentUnknown:
		return quoted(v.Name) + " has an unsupported file type."
	case v.Kind == AttachmentImage && !c.ImageInput:
		return "This vendor does not support image attachments."
	case v.Kind == AttachmentPDF && !c.FileInput:
		return "This vendor does not support PDF attachments."
	case v.Kind == AttachmentText && size > MaxInlineTextBytes:
		return fmt.Sprintf("%s exceeds the %s text attachment limit.", quoted(v.Name), FormatAttachmentSize(MaxInlineTextBytes))
	case size > MaxAttachmentBytes:
		return fmt.Sprintf("%s exceeds the %s file size limit.", quoted(v.Name), FormatAttachmentSize(MaxAttachmentBytes))
	case total+size > MaxAttachmentTotalBytes:
		return fmt.Sprintf("Total attachments exceed the %s turn limit.", FormatAttachmentSize(MaxAttachmentTotalBytes))
	}
	return ""
}

// quoted wraps a sanitised name in plain double quotes, as the TypeScript
// messages did; the name has no control characters, so nothing needs escaping.
func quoted(name string) string { return `"` + name + `"` }

// AttachmentUnavailable is the refusal when the vendor could not be probed, so
// its capability is unknown: the file may be fine, and trying again may work.
const AttachmentUnavailable = "The vendor could not be checked right now. Try again in a moment."

// UnavailableAttachmentVerdicts refuses every file with AttachmentUnavailable,
// keeping the sanitised names and normalised types a client would send.
func UnavailableAttachmentVerdicts(files []AttachmentCandidate) []AttachmentVerdict {
	out := make([]AttachmentVerdict, 0, len(files))
	for _, f := range files {
		name := SanitizeAttachmentName(f.Name)
		mt := NormalizeAttachmentMediaType(name, f.MediaType)
		out = append(out, AttachmentVerdict{Name: name, MediaType: mt, Kind: (&Attachment{MediaType: mt}).Kind(), Err: AttachmentUnavailable})
	}
	return out
}
