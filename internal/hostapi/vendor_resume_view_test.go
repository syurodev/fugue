package hostapi

import (
	"testing"

	"github.com/syurodev/fugue/internal/app"
)

func TestProtoVendorSessionCarriesCloseReasonAndResumable(t *testing.T) {
	t.Parallel()
	got := protoVendorSession(&app.VendorSessionView{ID: "s", State: "closed", CloseReason: "vendor_exit", Resumable: true})
	if got.GetCloseReason() != "vendor_exit" || !got.GetResumable() {
		t.Fatalf("close_reason=%q resumable=%v, want vendor_exit true", got.GetCloseReason(), got.GetResumable())
	}
}

func TestProtoVendorSessionCarriesTheLiveActivity(t *testing.T) {
	t.Parallel()
	got := protoVendorSession(&app.VendorSessionView{ID: "s", State: "ready", Activity: "requesting", ActivityThinkingTokens: 256})
	if got.GetActivity() != "requesting" || got.GetActivityThinkingTokens() != 256 {
		t.Fatalf("activity=%q tokens=%d, want requesting 256", got.GetActivity(), got.GetActivityThinkingTokens())
	}
	if idle := protoVendorSession(&app.VendorSessionView{ID: "s"}); idle.GetActivity() != "" || idle.GetActivityThinkingTokens() != 0 {
		t.Fatalf("an idle session reports activity %q and tokens %d", idle.GetActivity(), idle.GetActivityThinkingTokens())
	}
}

func TestProtoTranscriptViewCarriesTheTypedHook(t *testing.T) {
	t.Parallel()
	got := protoTranscriptView(&app.TranscriptView{Text: "boom", Hook: &app.TranscriptHook{Name: "PreToolUse:Bash", Event: "PreToolUse", Outcome: "error", ExitCode: 2, Answered: true}})
	hook := got.GetHook()
	if hook.GetName() != "PreToolUse:Bash" || hook.GetEvent() != "PreToolUse" || hook.GetOutcome() != "error" || hook.GetExitCode() != 2 || !hook.GetAnswered() {
		t.Fatalf("hook = %v", hook)
	}
	if got.GetText() != "boom" || len(got.GetSteps()) != 0 || got.GetTitle() != "" {
		t.Fatalf("view = %v", got)
	}
	if protoTranscriptView(&app.TranscriptView{Text: "x"}).GetHook() != nil {
		t.Fatal("a view without a hook carries none")
	}
}

func TestProtoVendorSessionCarriesTheTitle(t *testing.T) {
	t.Parallel()
	got := protoVendorSession(&app.VendorSessionView{ID: "s", Title: "Bloom filter false positives"})
	if got.GetTitle() != "Bloom filter false positives" {
		t.Fatalf("title = %q", got.GetTitle())
	}
}
