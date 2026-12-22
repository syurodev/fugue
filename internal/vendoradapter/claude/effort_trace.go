package claude

import (
	"bytes"
	"encoding/json"

	"github.com/syurodev/fugue/internal/process"
)

// The get_settings answer carries the merged settings, env included, so the
// vendor trace keeps only what the adapter reads of an effort answer.

// settingsTap cuts the effort control answers before they reach tap.
type settingsTap struct{ tap process.FrameTap }

// withoutSettings wraps tap; a nil tap stays nil.
func withoutSettings(tap process.FrameTap) process.FrameTap {
	if tap == nil {
		return nil
	}
	return settingsTap{tap: tap}
}

// Tap implements process.FrameTap.
func (t settingsTap) Tap(stream process.Stream, data []byte) {
	if stream == process.StreamStdout && bytes.Contains(data, []byte(`"`+effortRequestIDPrefix)) {
		data = cutSettings(data)
	}
	t.tap.Tap(stream, data)
}

func cutSettings(data []byte) []byte {
	var frame struct {
		Type     string `json:"type"`
		Response struct {
			Subtype   string              `json:"subtype"`
			RequestID string              `json:"request_id"`
			Response  wireAppliedSettings `json:"response"`
		} `json:"response"`
	}
	if json.Unmarshal(data, &frame) != nil {
		// Unreadable and possibly carrying settings: keep none of it.
		return []byte(`{"type":"effort_frame_omitted"}`)
	}
	if frame.Type != controlResponseFrame {
		return data
	}
	out, err := json.Marshal(frame)
	if err != nil {
		return []byte(`{"type":"effort_frame_omitted"}`)
	}
	return out
}

// Close implements process.FrameTap.
func (t settingsTap) Close() { t.tap.Close() }
