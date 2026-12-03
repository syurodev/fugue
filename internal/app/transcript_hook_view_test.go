package app

import (
	"context"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secrets"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vault"
)

func hookContent(output string, exit int) transcript.NoticeContent {
	return transcript.NoticeContent{Text: output, Hook: "PreToolUse:Bash", Event: "PreToolUse", Outcome: "error", ExitCode: &exit}
}

func TestHookNoticeViewCutsLongOutputAndMasksSecretsLikeToolOutput(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixtureWithVault(t, cheapVaultForHookView(t), func(context.Context) ([]secrets.KnownValue, error) {
		return []secrets.KnownValue{{Value: redact.NewSecret(knownAPIToken), Kind: secrets.KindCredential}}, nil
	})
	f.awaitKnownValues()
	token := githubToken()
	content := hookContent(secretText(200*1024, token), 2)
	content.Hook += " " + knownAPIToken
	view := buildItemView(content, transcript.Notice, f.service.redactor)
	if !view.Truncated || view.OmittedBytes <= 0 {
		t.Fatalf("view truncated=%v omitted=%d, want the long output cut like tool output", view.Truncated, view.OmittedBytes)
	}
	if len(view.Text) > 70*1024 {
		t.Fatalf("view text is %d bytes, want the tool-output limit", len(view.Text))
	}
	for name, text := range map[string]string{"text": view.Text, "title": view.Title, "steps": strings.Join(view.Steps, " ")} {
		if strings.Contains(text, token) || strings.Contains(text, knownAPIToken) {
			t.Fatalf("the %s of a hook view carries a secret", name)
		}
	}
	if want := []string{"PreToolUse", "error", "2"}; strings.Join(view.Steps, "|") != strings.Join(want, "|") {
		t.Fatalf("steps = %v, want event, outcome and exit code %v", view.Steps, want)
	}
}

func TestHookNoticeWithoutExitCodeHasAnEmptyExitStep(t *testing.T) {
	t.Parallel()
	content := transcript.NoticeContent{Hook: "SessionStart:startup", Event: "SessionStart", Outcome: transcript.HookOutcomeUnknown}
	view := buildItemView(content, transcript.Notice, passthroughRedactor{})
	if got := strings.Join(view.Steps, "|"); got != "SessionStart|"+transcript.HookOutcomeUnknown+"|" {
		t.Fatalf("steps = %q", got)
	}
}

func TestPlainNoticeViewKeepsItsTextOnly(t *testing.T) {
	t.Parallel()
	view := buildItemView(transcript.NoticeContent{Text: "compacting"}, transcript.Notice, passthroughRedactor{})
	if view.Text != "compacting" || view.Title != "" || len(view.Steps) != 0 {
		t.Fatalf("view = %+v", view)
	}
}

func TestHookNoticeContentIsFittedAsOneStoredPayload(t *testing.T) {
	t.Parallel()
	content := hookContent(strings.Repeat("x", 300*1024), 1)
	data, truncated, original, _, err := fitContentBoxed(content, 64*1024)
	if err != nil || !truncated || original != 300*1024 {
		t.Fatalf("fit: err=%v truncated=%v original=%d", err, truncated, original)
	}
	if len(data) > 64*1024 || !strings.Contains(string(data), `"ExitCode":1`) || !strings.Contains(string(data), "PreToolUse:Bash") {
		t.Fatalf("fitted payload lost the hook fields or the limit (%d bytes)", len(data))
	}
}

type passthroughRedactor struct{}

func (passthroughRedactor) Redact(s string) string { return s }

func cheapVaultForHookView(t *testing.T) *vault.Service {
	t.Helper()
	return cheapvault.Unlocked(t)
}
