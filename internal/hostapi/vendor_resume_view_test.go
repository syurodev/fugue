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
