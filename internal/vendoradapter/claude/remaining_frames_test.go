package claude

// FUG-189: the last top-level frames that were still unsupported notices.
// tool_use_summary and prompt_suggestion are silent, auth_status feeds the
// login state. The frames under testdata/system follow the shapes of the
// Claude Agent SDK (SDKToolUseSummaryMessage, SDKPromptSuggestionMessage,
// SDKAuthStatusMessage).

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

func TestRemainingTopLevelFramesStaySilent(t *testing.T) {
	t.Parallel()
	for _, frame := range []string{"tool_use_summary", "prompt_suggestion", "auth_status_authenticating", "auth_status_done"} {
		t.Run(frame, func(t *testing.T) {
			t.Parallel()
			n := NewNormalizer("s")
			n.BeginTurn("t1")
			obs := feed(t, n, systemFrame(t, frame))
			if len(obs.Records) != 0 || len(obs.Updates) != 0 || obs.AuthFailed || obs.Activity != nil {
				t.Fatalf("want silence, got %+v", obs)
			}
		})
	}
}

func TestSilentTopLevelFramesLeaveTheLiveActivityAlone(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	n.setActivityName(activityRetrying)
	before := n.activity
	for _, frame := range []string{"tool_use_summary", "prompt_suggestion", "auth_status_authenticating"} {
		feed(t, n, systemFrame(t, frame))
	}
	if n.activity != before {
		t.Fatalf("activity = %+v, want %+v", n.activity, before)
	}
}

func TestAuthStatusFailureIsOneWarningAndTellsTheHostLoginFailed(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feedRef(t, n, systemFrame(t, "auth_status_failed"))
	item := oneRecord(t, obs)
	if label, ok := vendor.UnsupportedNoticeLabel([]transcript.Item{item}); ok {
		t.Fatalf("became notice(%s)", label)
	}
	if !obs.AuthFailed {
		t.Error("the observation does not tell the host the login failed")
	}
	meta := metaOf[transcript.NoticeMetadata](t, item.Metadata)
	if meta.Code != noticeCodeAuthFailed || meta.Level != noticeLevelWarn {
		t.Errorf("metadata = %+v", meta)
	}
	content := contentOf[transcript.NoticeContent](t, item.Content)
	if content.Text != authFailedText {
		t.Errorf("text = %q, want the fixed sentence", content.Text)
	}
	for _, leak := range []string{"vendor text", "abc-secret", "token"} {
		if strings.Contains(content.Text, leak) {
			t.Errorf("notice text leaks %q", leak)
		}
	}
}

func TestAuthStatusFailureRepeatsStaySilentUntilTheStateClears(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	first := feed(t, n, systemFrame(t, "auth_status_failed"))
	oneRecord(t, &first)
	again := feed(t, n, systemFrame(t, "auth_status_failed"))
	if len(again.Records) != 0 || again.AuthFailed {
		t.Fatalf("a repeated failure gave %d records, AuthFailed=%v", len(again.Records), again.AuthFailed)
	}
	// A new attempt that gets going, then fails again, is a new failure.
	feed(t, n, systemFrame(t, "auth_status_authenticating"))
	next := feed(t, n, systemFrame(t, "auth_status_failed"))
	oneRecord(t, &next)
	if !next.AuthFailed {
		t.Error("the second failure after a fresh attempt did not reach the host")
	}
}

func TestAuthStatusWithAnUnreadableShapeStaysUnsupported(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, systemFrame(t, "auth_status_malformed"))
	if label, ok := vendor.UnsupportedNoticeLabel(obs.Records); !ok || label != "auth_status" {
		t.Fatalf("label = %q ok=%v, want unsupported auth_status", label, ok)
	}
	if obs.AuthFailed {
		t.Error("an unreadable frame must not mark the login failed")
	}
}
