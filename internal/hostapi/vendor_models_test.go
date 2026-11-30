package hostapi

// ListVendorModels over a real host whose three vendor adapters run this test
// binary as the vendor CLI (FUG-125): the RPC maps each vendor's listing and
// rejects an unspecified vendor typed.

import (
	"testing"

	"connectrpc.com/connect"

	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

func listVendorModels(t *testing.T, vh *vendorHost, vendor vendorsv1.Vendor) *vendorsv1.ListVendorModelsResponse {
	t.Helper()
	res, err := vh.vendors.ListVendorModels(t.Context(), connect.NewRequest(&vendorsv1.ListVendorModelsRequest{Vendor: vendor}))
	if err != nil {
		t.Fatal(err)
	}
	return res.Msg
}

// assertListingAnswer pins one mapped answer: the count, no reason and no
// refresh flag, and the first model's shape.
func assertListingAnswer(t *testing.T, msg *vendorsv1.ListVendorModelsResponse, wantCount int, firstID, firstLabel string, firstDefault bool) {
	t.Helper()
	if len(msg.GetModels()) != wantCount || msg.GetUnavailableReason() != "" || msg.GetRefreshing() {
		t.Fatalf("answer = %+v, want %d models without a reason", msg.GetModels(), wantCount)
	}
	got := msg.GetModels()[0]
	if got.GetId() != firstID || got.GetLabel() != firstLabel || got.GetIsDefault() != firstDefault {
		t.Fatalf("models[0] = %+v, want id %q label %q default %v", got, firstID, firstLabel, firstDefault)
	}
}

func TestListVendorModelsMapsTheClaudeListing(t *testing.T) {
	t.Parallel()
	vh := startVendorHost(t, false)
	assertListingAnswer(t, listVendorModels(t, vh, vendorsv1.Vendor_VENDOR_CLAUDE), 3, "default", "Default model", true)
}

func TestListVendorModelsMapsTheCodexListing(t *testing.T) {
	t.Parallel()
	vh := startVendorHost(t, false)
	assertListingAnswer(t, listVendorModels(t, vh, vendorsv1.Vendor_VENDOR_CODEX), 1, "gpt-listed", "Listed", true)
}

func TestListVendorModelsMapsTheAgyListing(t *testing.T) {
	t.Parallel()
	vh := startVendorHost(t, false)
	assertListingAnswer(t, listVendorModels(t, vh, vendorsv1.Vendor_VENDOR_AGY), 2, "gemini-4-neon-high", "Gemini 4 Neon (High)", false)
}

func TestListVendorModelsRejectsAnUnspecifiedVendor(t *testing.T) {
	t.Parallel()
	vh := startVendorHost(t, false)
	_, err := vh.vendors.ListVendorModels(t.Context(), connect.NewRequest(&vendorsv1.ListVendorModelsRequest{}))
	if err == nil {
		t.Fatal("the unspecified vendor must be a typed rejection")
	}
	if connect.CodeOf(err) == connect.CodeUnknown {
		t.Fatalf("error = %v, want the host's typed vendor rejection", err)
	}
}
