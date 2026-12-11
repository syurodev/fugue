package vendor

import (
	"context"
	"encoding/json"
	"log/slog"

	"github.com/syurodev/fugue/internal/transcript"
)

func effectiveLogger(logger *slog.Logger) *slog.Logger {
	if logger != nil {
		return logger
	}
	return slog.Default()
}

// LogProtocolFrame emits a metadata-only DEBUG log for one vendor protocol frame.
func LogProtocolFrame(ctx context.Context, logger *slog.Logger, sessionID, direction, frameType string, byteSize int) {
	effectiveLogger(logger).DebugContext(ctx, "vendor protocol frame",
		"session_id", sessionID,
		"direction", direction,
		"type", frameType,
		"bytes", byteSize,
	)
}

// LogControlFrame emits a metadata-only DEBUG log for one control frame of a
// vendor that correlates requests and answers by id: the frame type and its
// request id, never content. The id comes from vendor output, so it is
// sanitized like a label.
func LogControlFrame(ctx context.Context, logger *slog.Logger, sessionID, direction, frameType, requestID string) {
	effectiveLogger(logger).DebugContext(ctx, "vendor control frame",
		"session_id", sessionID,
		"direction", direction,
		"type", frameType,
		"request_id", SanitizeLabel(requestID),
	)
}

// maxUnsupportedLabel caps the label so a hostile vendor cannot flood the log.
const maxUnsupportedLabel = 64

// SanitizeLabel keeps only [A-Za-z0-9_./:-] (Codex methods are camelCase and
// agy labels carry "acp:"), replaces every other byte with an
// underscore and cuts the result at 64 characters. The label comes from vendor
// output, so it must not carry content or control characters into the log.
func SanitizeLabel(label string) string {
	out := make([]byte, 0, min(len(label), maxUnsupportedLabel))
	for i := 0; i < len(label) && len(out) < maxUnsupportedLabel; i++ {
		c := label[i]
		switch {
		case c >= 'a' && c <= 'z', c >= 'A' && c <= 'Z', c >= '0' && c <= '9', c == '_', c == '.', c == '/', c == ':', c == '-':
			out = append(out, c)
		default:
			out = append(out, '_')
		}
	}
	return string(out)
}

// LogUnsupportedEvent emits a metadata-only INFO log when a vendor emits an unsupported event.
// label is the full event label (type/subtype or method) and is sanitized here.
func LogUnsupportedEvent(ctx context.Context, logger *slog.Logger, sessionID, vendorName, label string) {
	effectiveLogger(logger).InfoContext(ctx, "vendor unsupported event",
		"session_id", sessionID,
		"vendor", vendorName,
		"event_type", SanitizeLabel(label),
	)
}

// UnsupportedNoticeLabel returns the label of the first unsupported_event notice
// in items. The normalizers already carry the full label on the notice (its text,
// or its raw ref for agy), so readers learn it without parsing the line again.
func UnsupportedNoticeLabel(items []transcript.Item) (string, bool) {
	for i := range items {
		if items[i].Kind != transcript.Notice {
			continue
		}
		meta, ok := items[i].Metadata.(transcript.NoticeMetadata)
		if !ok || meta.Code != "unsupported_event" {
			continue
		}
		if content, ok := items[i].Content.(transcript.NoticeContent); ok && content.Text != "" {
			return content.Text, true
		}
		return items[i].RawRef, true
	}
	return "", false
}

// JSONFrameType extracts only the top-level method or type name from a JSON frame.
func JSONFrameType(raw []byte) string {
	var header struct {
		Type   string          `json:"type"`
		Method string          `json:"method"`
		ID     json.RawMessage `json:"id"`
	}
	if err := json.Unmarshal(raw, &header); err != nil {
		return "malformed"
	}
	if header.Method != "" {
		return header.Method
	}
	if header.Type != "" {
		return header.Type
	}
	if len(header.ID) > 0 {
		return "response"
	}
	return "unknown"
}
