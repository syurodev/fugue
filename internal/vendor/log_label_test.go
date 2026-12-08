package vendor

import (
	"bytes"
	"context"
	"log/slog"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/testutil"
)

func TestSanitizeLabel(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct{ name, in, want string }{
		{"keeps allowed", "system/permission_check_status", "system/permission_check_status"},
		{"codex method", "item/agentMessage/delta", "item/agentMessage/delta"},
		{"agy update", "acp:session/update", "acp:session/update"},
		{"replaces others", "Sys tem;acp\n\"x\"", "Sys_tem_acp__x_"},
		{"multibyte", "é", "__"},
		{"empty", "", ""},
		{"caps at 64", strings.Repeat("a", 100), strings.Repeat("a", 64)},
		{"caps after replace", strings.Repeat("%", 70), strings.Repeat("_", 64)},
	} {
		if got := SanitizeLabel(tc.in); got != tc.want {
			t.Errorf("%s: SanitizeLabel(%q) = %q, want %q", tc.name, tc.in, got, tc.want)
		}
	}
}

func TestLogUnsupportedEventCarriesFullSanitizedLabel(t *testing.T) {
	t.Parallel()
	var buf testutil.SyncBuffer
	logger := slog.New(slog.NewTextHandler(&buf, nil))
	LogUnsupportedEvent(context.Background(), logger, "s1", "claude", "system/permission_check_status\nsecret value")
	out := buf.String()
	if !strings.Contains(out, "event_type=system/permission_check_status_secret_value") {
		t.Fatalf("log = %q", out)
	}
	if strings.Contains(out, "\nsecret") {
		t.Fatalf("log leaked raw label: %q", out)
	}
}

func TestUnsupportedNoticeLabel(t *testing.T) {
	t.Parallel()
	meta := transcript.NoticeMetadata{Code: "unsupported_event"}
	for _, tc := range []struct {
		name  string
		items []transcript.Item
		want  string
		ok    bool
	}{
		{"none", []transcript.Item{{Kind: transcript.UserMessage}}, "", false},
		{"other notice", []transcript.Item{{Kind: transcript.Notice, Metadata: transcript.NoticeMetadata{Code: "other"}}}, "", false},
		{"text label", []transcript.Item{{Kind: transcript.Notice, Metadata: meta, Content: transcript.NoticeContent{Text: "system/x"}, RawRef: "uuid"}}, "system/x", true},
		{"raw ref fallback", []transcript.Item{{Kind: transcript.Notice, Metadata: meta, RawRef: "acp:foo"}}, "acp:foo", true},
	} {
		got, ok := UnsupportedNoticeLabel(tc.items)
		if got != tc.want || ok != tc.ok {
			t.Errorf("%s: got (%q,%v), want (%q,%v)", tc.name, got, ok, tc.want, tc.ok)
		}
	}
}
