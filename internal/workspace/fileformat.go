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
// restores them byte for byte. Mixed line endings are saved in the majority
// style, the one lossy corner of the format.

// Line endings a file can use.
const (
	LineEndingLF   = "lf"
	LineEndingCRLF = "crlf"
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
	if crlf > bytes.Count(raw, []byte("\n"))-crlf {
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
