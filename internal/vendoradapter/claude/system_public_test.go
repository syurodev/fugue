package claude

// FUG-217: every public system frame is mapped, silent or visible, and the
// code_change_published row is de-duplicated per turn. The frames under
// testdata/system are the shapes the CLI's stream-json declares.

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

func systemFrame(t *testing.T, name string) string {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join("testdata", "system", name+".json"))
	if err != nil {
		t.Fatalf("read frame %s: %v", name, err)
	}
	return strings.TrimSpace(string(raw))
}

func TestPublicSystemFramesMapToSilenceOrANotice(t *testing.T) {
	t.Parallel()
	type want struct {
		frame, code, level, text string // empty code: silent
	}
	cases := []want{
		{frame: "vcs_state_changed"},
		{frame: "control_request_progress"},
		{frame: "elicitation_complete"},
		{frame: "notification"},
		{frame: "session_state_changed"},
		{frame: "worker_shutting_down"},
		{frame: "informational_info"},
		{frame: "plugin_install_completed"},
		{frame: "informational_warning", code: "vendor_informational", level: "warning", text: "Claude reported a warning"},
		{frame: "informational_suggestion", code: "vendor_informational", level: "info", text: "Claude has a suggestion"},
		{frame: "mirror_error", code: "transcript_mirror_error", level: "warning", text: "Claude could not mirror the session transcript to its store"},
		{frame: "model_refusal_fallback", code: "model_refusal_fallback", level: "warning", text: "model-a declined the request; retried on model-b"},
		{frame: "model_refusal_fallback_local", code: "model_refusal_fallback", level: "warning", text: "Claude declined the request and retried on a fallback model (this response only)"},
		{frame: "model_refusal_no_fallback", code: "model_refusal_no_fallback", level: "warning", text: "Claude declined the request and no fallback model was available"},
		{frame: "plugin_install_failed", code: "plugin_install_failed", level: "warning", text: "A Claude plugin failed to install"},
		{frame: "session_writes_lost", code: "session_writes_lost", level: "warning", text: "Claude could not save the session transcript and its settings: the disk is full"},
	}
	for _, c := range cases {
		t.Run(c.frame, func(t *testing.T) {
			t.Parallel()
			n := NewNormalizer("s")
			n.BeginTurn("t1")
			obs := feed(t, n, systemFrame(t, c.frame))
			if label, ok := vendor.UnsupportedNoticeLabel(obs.Records); ok {
				t.Fatalf("became notice(%s)", label)
			}
			if c.code == "" {
				if len(obs.Records) != 0 || len(obs.Updates) != 0 {
					t.Fatalf("want silence, got %d records", len(obs.Records))
				}
				return
			}
			item := oneRecord(t, &obs)
			meta := metaOf[transcript.NoticeMetadata](t, item.Metadata)
			if meta.Code != c.code || meta.Level != c.level {
				t.Errorf("metadata = %+v, want code %s level %s", meta, c.code, c.level)
			}
			content := contentOf[transcript.NoticeContent](t, item.Content)
			if content.Text != c.text || content.Link != "" {
				t.Errorf("content = %+v, want text %q", content, c.text)
			}
			for _, leak := range []string{"/work/", "vendor text", "ECONNRESET", "clone failed"} {
				if strings.Contains(content.Text, leak) {
					t.Errorf("notice text leaks %q", leak)
				}
			}
		})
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
	n.BeginTurn("t2")
	next := feed(t, n, systemFrame(t, "code_change_published_pushed"))
	if item := oneRecord(t, &next); item.TurnID != "t2" {
		t.Errorf("new row turn = %q, want t2", item.TurnID)
	}
}
