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
	if view.Hook == nil {
		t.Fatal("a hook view carries its typed hook")
	}
	for name, text := range map[string]string{"text": view.Text, "name": view.Hook.Name, "event": view.Hook.Event, "outcome": view.Hook.Outcome} {
		if strings.Contains(text, token) || strings.Contains(text, knownAPIToken) {
			t.Fatalf("the %s of a hook view carries a secret", name)
		}
	}
	want := TranscriptHook{Name: view.Hook.Name, Event: "PreToolUse", Outcome: "error", ExitCode: 2, Answered: true}
	if !strings.HasPrefix(view.Hook.Name, "PreToolUse:Bash") || *view.Hook != want {
		t.Fatalf("hook = %+v, want %+v", *view.Hook, want)
	}
	if view.Title != "" || len(view.Steps) != 0 {
		t.Fatalf("title %q and steps %v must stay empty: they are not the hook's", view.Title, view.Steps)
	}
}

func TestHookNoticeWithoutExitCodeHasAnEmptyExitStep(t *testing.T) {
	t.Parallel()
	content := transcript.NoticeContent{Hook: "SessionStart:startup", Event: "SessionStart", Outcome: transcript.HookOutcomeUnknown}
	view := buildItemView(content, transcript.Notice, passthroughRedactor{})
	want := TranscriptHook{Name: "SessionStart:startup", Event: "SessionStart", Outcome: transcript.HookOutcomeUnknown}
	if view.Hook == nil || *view.Hook != want {
		t.Fatalf("hook = %+v, want %+v", view.Hook, want)
	}
}

func TestPlainNoticeViewKeepsItsTextOnly(t *testing.T) {
	t.Parallel()
	view := buildItemView(transcript.NoticeContent{Text: "compacting"}, transcript.Notice, passthroughRedactor{})
	if view.Text != "compacting" || view.Title != "" || len(view.Steps) != 0 || view.Hook != nil {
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

func TestVendorExitNoticeViewCarriesTheExitCodeTyped(t *testing.T) {
	t.Parallel()
	code := 1
	content := transcript.NoticeContent{Text: vendorExitText(&vendorExit{code: code, tail: "boom"}), ExitCode: &code}
	view := buildItemView(content, transcript.Notice, passthroughRedactor{})
	if view.ExitCode == nil || *view.ExitCode != 1 || view.Hook != nil {
		t.Fatalf("exit code = %v hook = %+v, want 1 and no hook", view.ExitCode, view.Hook)
	}
	plain := buildItemView(transcript.NoticeContent{Text: "x"}, transcript.Notice, passthroughRedactor{})
	if plain.ExitCode != nil {
		t.Fatalf("a plain notice carries exit code %v", *plain.ExitCode)
	}
}

func TestCodeChangeNoticeViewCarriesItsLink(t *testing.T) {
	t.Parallel()
	content := transcript.NoticeContent{Text: "Opened pull request acme/widgets #42", Link: "https://github.com/acme/widgets/pull/42"}
	view := buildItemView(content, transcript.Notice, passthroughRedactor{})
	if view.Text != content.Text || view.Link != content.Link {
		t.Fatalf("view = %+v, want the text and the link", view)
	}
	if plain := buildItemView(transcript.NoticeContent{Text: "x"}, transcript.Notice, passthroughRedactor{}); plain.Link != "" {
		t.Fatalf("a plain notice carries link %q", plain.Link)
	}
}
