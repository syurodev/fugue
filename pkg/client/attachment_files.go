package client

import (
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
)

// AttachmentMaxBytes is the per-file attachment limit the host enforces
// (vendor-runtime §9.1); the client refuses early so a picked file that the
// host would refuse is never read whole.
const AttachmentMaxBytes = 20 << 20

// AttachmentMaxCount and AttachmentMaxTotalBytes are the host's other limits.
// internal/vendor holds the authoritative values and a test pins these equal:
// packages under pkg never import internal ones.
const (
	AttachmentMaxCount      = 10
	AttachmentMaxTotalBytes = 25 << 20
)

// The refusals of ReadAttachmentFile.
var (
	ErrAttachmentTooLarge = errors.New("the attachment is over the size limit")
	ErrAttachmentType     = errors.New("the attachment is not an image, a PDF or a text file")
	ErrAttachmentNotFile  = errors.New("the attachment path is not a regular file")
)

const (
	mediaPDF   = "application/pdf"
	mediaPNG   = "image/png"
	mediaPlain = "text/plain"
)

// ReadAttachmentFile reads a file the user picked in the desktop's chooser as
// an attachment: a regular file within AttachmentMaxBytes whose type is an
// image, a PDF or text. The bytes are untrusted data and are never logged.
func ReadAttachmentFile(path string) (att Attachment, retErr error) {
	clean := filepath.Clean(path)
	f, err := os.Open(clean)
	if err != nil {
		return Attachment{}, fmt.Errorf("open the attachment: %w", err)
	}
	defer func() {
		if cerr := f.Close(); cerr != nil && retErr == nil {
			att, retErr = Attachment{}, fmt.Errorf("close the attachment: %w", cerr)
		}
	}()
	info, err := f.Stat()
	if err != nil {
		return Attachment{}, fmt.Errorf("stat the attachment: %w", err)
	}
	if !info.Mode().IsRegular() {
		return Attachment{}, ErrAttachmentNotFile
	}
	if info.Size() > AttachmentMaxBytes {
		return Attachment{}, ErrAttachmentTooLarge
	}
	data, err := io.ReadAll(io.LimitReader(f, AttachmentMaxBytes+1))
	if err != nil {
		return Attachment{}, fmt.Errorf("read the attachment: %w", err)
	}
	if len(data) > AttachmentMaxBytes {
		return Attachment{}, ErrAttachmentTooLarge
	}
	name := filepath.Base(clean)
	mt := AttachmentMediaType(name, data[:min(len(data), 512)])
	if mt == "" {
		return Attachment{}, ErrAttachmentType
	}
	return Attachment{Name: name, MediaType: mt, Data: data}, nil
}

// AttachmentMediaType names a file's media type from its extension, falling
// back to sniffing its first bytes; empty means a type the host refuses.
func AttachmentMediaType(name string, head []byte) string {
	switch strings.ToLower(filepath.Ext(name)) {
	case ".png":
		return mediaPNG
	case ".jpg", ".jpeg":
		return "image/jpeg"
	case ".gif":
		return "image/gif"
	case ".webp":
		return "image/webp"
	case ".pdf":
		return mediaPDF
	case ".txt", ".md", ".mdx", ".go", ".py", ".js", ".ts", ".json", ".yaml", ".yml", ".toml", ".rs", ".java",
		".c", ".h", ".sh", ".sql", ".csv", ".html", ".css", ".xml", ".log":
		return mediaPlain
	}
	sniffed, _, _ := strings.Cut(http.DetectContentType(head), ";")
	switch {
	case sniffed == mediaPNG, sniffed == "image/jpeg", sniffed == "image/gif", sniffed == "image/webp", sniffed == mediaPDF:
		return sniffed
	case strings.HasPrefix(sniffed, "text/"):
		return mediaPlain
	}
	return ""
}
