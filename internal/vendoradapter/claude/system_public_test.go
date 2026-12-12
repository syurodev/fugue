package claude

// FUG-217: every public system frame is mapped, silent or visible, and the
// code_change_published row is de-duplicated per turn. The frames under
// testdata/system are the shapes the CLI's stream-json declares.

import (
	"path/filepath"
	"strings"
	"testing"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

func systemFrame(t *testing.T, name string) string {
	t.Helper()
	return strings.TrimSpace(string(readFile(t, filepath.Join("testdata", "system", name+".json"))))
}

func TestPublicSystemFramesStaySilent(t *testing.T) {
	t.Parallel()
	for _, frame := range []string{
		"vcs_state_changed", "control_request_progress", "elicitation_complete", "notification_empty",
		"session_state_changed", "worker_shutting_down", "plugin_install_completed",
	} {
		t.Run(frame, func(t *testing.T) {
			t.Parallel()
			n := NewNormalizer("s")
			n.BeginTurn("t1")
			obs := feed(t, n, systemFrame(t, frame))
			if len(obs.Records) != 0 || len(obs.Updates) != 0 {
				t.Fatalf("want silence, got %d records", len(obs.Records))
			}
		})
	}
}

func TestPublicSystemFramesBecomeAFixedNotice(t *testing.T) {
	t.Parallel()
	cases := []struct{ frame, code, level, text string }{
		{"informational_warning", noticeCodeVendorInfo, noticeLevelWarn, "hook said /work/repo/secret failed"},
		{"informational_suggestion", noticeCodeVendorInfo, noticeLevelInfo, "try /compact"},
		{"informational_info", noticeCodeVendorInfo, noticeLevelInfo, "all good"},
		{"informational_dirty", noticeCodeVendorInfo, noticeLevelInfo, "hook said:\n\n**bold** <b>x</b>"},
		{"informational_empty_warning", noticeCodeVendorInfo, noticeLevelWarn, "Claude reported a warning"},
		{"notification", noticeCodeVendorNotification, noticeLevelInfo, "Rate limit near"},
		{"mirror_error", noticeCodeMirrorError, noticeLevelWarn, "Claude could not mirror the session transcript to its store"},
		{"model_refusal_fallback", noticeCodeRefusalFallback, noticeLevelWarn, "model-a declined the request; retried on model-b"},
		{"model_refusal_fallback_local", noticeCodeRefusalFallback, noticeLevelWarn, "Claude declined the request and retried on a fallback model (this response only)"},
		{"model_refusal_no_fallback", noticeCodeRefusalNoFallback, noticeLevelWarn, "Claude declined the request and no fallback model was available. Rephrase the request or switch to another model."},
		{"plugin_install_failed", noticeCodePluginInstall, noticeLevelWarn, "A Claude plugin failed to install"},
		{"session_writes_lost", noticeCodeWritesLost, noticeLevelWarn, "Claude could not save the session transcript and its settings: the disk is full"},
	}
	for _, c := range cases {
		t.Run(c.frame, func(t *testing.T) {
			t.Parallel()
			assertFixedNotice(t, c.frame, c.code, c.level, c.text)
		})
	}
}

func assertFixedNotice(t *testing.T, frame, code, level, text string) {
	t.Helper()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	item := oneRecord(t, feedRef(t, n, systemFrame(t, frame)))
	if label, ok := vendor.UnsupportedNoticeLabel([]transcript.Item{item}); ok {
		t.Fatalf("became notice(%s)", label)
	}
	meta := metaOf[transcript.NoticeMetadata](t, item.Metadata)
	if meta.Code != code || meta.Level != level {
		t.Errorf("metadata = %+v, want code %s level %s", meta, code, level)
	}
	content := contentOf[transcript.NoticeContent](t, item.Content)
	if content.Text != text || content.Link != "" {
		t.Errorf("content = %+v, want text %q", content, text)
	}
	for _, leak := range []string{"vendor text", "ECONNRESET", "clone failed"} {
		if strings.Contains(content.Text, leak) {
			t.Errorf("notice text leaks %q", leak)
		}
	}
}

func TestCodeChangePublishedBecomesACompactRow(t *testing.T) {
	t.Parallel()
	cases := []struct{ frame, text, link string }{
		{"code_change_published_created", "Opened pull request acme/widgets #42", "https://github.com/acme/widgets/pull/42"},
		{"code_change_published_pushed", "Pushed to pull request acme/widgets #42", "https://github.com/acme/widgets/pull/42"},
		{"code_change_published_gitlab_noaction", "Published merge request acme/group/widgets #7", "https://gitlab.example/acme/group/widgets/-/merge_requests/7"},
		{"code_change_published_badurl", "Opened pull request acme/widgets #43", ""},
		{"code_change_published_httpurl", "Opened pull request acme/widgets #44", ""},
	}
	for _, c := range cases {
		t.Run(c.frame, func(t *testing.T) {
			t.Parallel()
			n := NewNormalizer("s")
			n.BeginTurn("t1")
			item := oneRecord(t, feedRef(t, n, systemFrame(t, c.frame)))
			meta := metaOf[transcript.NoticeMetadata](t, item.Metadata)
			content := contentOf[transcript.NoticeContent](t, item.Content)
			if meta.Code != "code_change_published" || meta.Level != "info" {
				t.Errorf("metadata = %+v", meta)
			}
			if content.Text != c.text || content.Link != c.link {
				t.Errorf("content = %+v, want %q link %q", content, c.text, c.link)
			}
		})
	}
}

func TestCodeChangeWithAnUnsafeRepoStaysUnsupported(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, systemFrame(t, "code_change_published_badrepo"))
	if label, ok := vendor.UnsupportedNoticeLabel(obs.Records); !ok || label != "system/code_change_published" {
		t.Fatalf("label = %q ok=%v, want unsupported system/code_change_published", label, ok)
	}
}

func TestCodeChangeRepeatsInOneTurnGiveOneRowAndANewTurnGivesANewRow(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	first := feed(t, n, systemFrame(t, "code_change_published_pushed"))
	oneRecord(t, &first)
	for range 2 {
		again := feed(t, n, systemFrame(t, "code_change_published_pushed"))
		if len(again.Records) != 0 || len(again.Updates) != 0 {
			t.Fatalf("a repeated push added %d records, %d updates", len(again.Records), len(again.Updates))
		}
	}
	// Another action on the same change is its own row.
	created := feed(t, n, systemFrame(t, "code_change_published_created"))
	oneRecord(t, &created)
	if len(n.published) != 2 {
		t.Fatalf("published keys in turn t1 = %d, want 2", len(n.published))
	}
	n.BeginTurn("t2")
	next := feed(t, n, systemFrame(t, "code_change_published_pushed"))
	if item := oneRecord(t, &next); item.TurnID != "t2" {
		t.Errorf("new row turn = %q, want t2", item.TurnID)
	}
	if len(n.published) != 1 || n.publishedTurn != "t2" {
		t.Errorf("after a turn change published holds %d keys for %q, want 1 for t2", len(n.published), n.publishedTurn)
	}
}

func TestSanitizeVendorText(t *testing.T) {
	t.Parallel()
	long := strings.Repeat("é", 2000)
	cases := []struct{ name, in, want string }{
		{"plain", "hello", "hello"},
		{"keeps markup as text", "**a** <b>c</b> [l](https://x.test)", "**a** <b>c</b> [l](https://x.test)"},
		{"drops control characters", "a\x00b\x07c\x1b[31md\r", "abc[31md"},
		{"drops bidi overrides", "a\u202eb\u2066c", "abc"},
		{"tab becomes a space", "a\tb", "a b"},
		{"keeps single and double newlines", "a\nb\n\nc", "a\nb\n\nc"},
		{"collapses blank runs", "a\n\n\n\n\nb", "a\n\nb"},
		{"trims the ends", "\n\n a \n\n", "a"},
		{"empty after cleaning", "\x00\x07 \n", ""},
	}
	for _, c := range cases {
		if got := sanitizeVendorText(c.in); got != c.want {
			t.Errorf("%s: got %q, want %q", c.name, got, c.want)
		}
	}
	got := sanitizeVendorText(long)
	if len(got) > maxVendorTextBytes+len("…") || !strings.HasSuffix(got, "…") || !utf8.ValidString(got) {
		t.Errorf("long text: %d bytes, valid=%v, suffix ellipsis=%v", len(got), utf8.ValidString(got), strings.HasSuffix(got, "…"))
	}
	if short := sanitizeVendorText(strings.Repeat("a", maxVendorTextBytes)); strings.HasSuffix(short, "…") {
		t.Error("text at the cap must not be cut")
	}
}
