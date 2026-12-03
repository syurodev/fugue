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
