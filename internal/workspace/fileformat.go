package workspace

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"strings"
)

// The byte-level shape of an editable file (file editor §4.1, FE-15). The
// editor works on a buffer with LF line endings, without a BOM and without the
// final newline; the host keeps the three facts a save must give back and
// restores them byte for byte. A file with mixed line endings is the exception:
// there is no single ending to restore, so its buffer keeps every CR and LF as
// read, including the final one, and a save writes the buffer as given.

// Line endings a file can use.
const (
	LineEndingLF   = "lf"
	LineEndingCRLF = "crlf"
	// LineEndingMixed marks a file with both CRLF and bare LF line endings.
	LineEndingMixed = "mixed"
)

const utf8BOM = "\xef\xbb\xbf"

// FileFormat is what a save restores around the editor's buffer.
type FileFormat struct {
	LineEnding   string
	BOM          bool
	FinalNewline bool
}

// FileStamp identifies one state of a file's bytes. Version is the lowercase
// hex SHA-256 of the bytes on disk, empty when the file was too large to hash.
type FileStamp struct {
	Version string
	Size    int64
	MtimeNS int64
}

// contentVersion is the lowercase hex SHA-256 of raw.
func contentVersion(raw []byte) string {
	sum := sha256.Sum256(raw)
	return hex.EncodeToString(sum[:])
}

// decodeEditable turns the bytes on disk into the editor's buffer and the
// format to restore. The caller has checked that raw is UTF-8 text.
func decodeEditable(raw []byte) (string, FileFormat) {
	f := FileFormat{LineEnding: LineEndingLF}
	if bytes.HasPrefix(raw, []byte(utf8BOM)) {
		f.BOM = true
		raw = raw[len(utf8BOM):]
	}
	crlf := bytes.Count(raw, []byte("\r\n"))
	bare := bytes.Count(raw, []byte("\n")) - crlf
	if crlf > 0 && bare > 0 {
		f.LineEnding = LineEndingMixed
		return string(raw), f
	}
	if crlf > 0 {
		f.LineEnding = LineEndingCRLF
	}
	text := string(raw)
	if crlf > 0 {
		text = strings.ReplaceAll(text, "\r\n", "\n")
	}
	if strings.HasSuffix(text, "\n") {
		f.FinalNewline = true
		text = text[:len(text)-1]
	}
	return text, f
}

// encodeEditable is decodeEditable's inverse: the buffer back into the file's
// own line ending, BOM and final newline, adding and trimming nothing else.
func encodeEditable(content string, f FileFormat) []byte {
	if f.LineEnding == LineEndingMixed {
		if f.BOM {
			content = utf8BOM + content
		}
		return []byte(content)
	}
	content = strings.ReplaceAll(content, "\r\n", "\n")
	if f.FinalNewline {
		content += "\n"
	}
	if f.LineEnding == LineEndingCRLF {
		content = strings.ReplaceAll(content, "\n", "\r\n")
	}
	if f.BOM {
		content = utf8BOM + content
	}
	return []byte(content)
}

// EditableText is the text of raw as the editor's buffer holds it: no BOM, LF
// line endings (a file with mixed endings keeps them), no final newline. The
// File | Diff baseline goes through it so it is comparable with the buffer.
func EditableText(raw []byte) string {
	text, _ := decodeEditable(raw)
	return text
}
