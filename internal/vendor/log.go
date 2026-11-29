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

// LogUnsupportedEvent emits a metadata-only INFO log when a vendor emits an unsupported event type.
func LogUnsupportedEvent(ctx context.Context, logger *slog.Logger, sessionID, vendorName, eventType string) {
	effectiveLogger(logger).InfoContext(ctx, "vendor unsupported event",
		"session_id", sessionID,
		"vendor", vendorName,
		"event_type", eventType,
	)
}

// HasUnsupportedNotice reports whether any item is an unsupported_event notice.
func HasUnsupportedNotice(items []transcript.Item) bool {
	for i := range items {
		if items[i].Kind != transcript.Notice {
			continue
		}
		if meta, ok := items[i].Metadata.(transcript.NoticeMetadata); ok && meta.Code == "unsupported_event" {
			return true
		}
	}
	return false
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
