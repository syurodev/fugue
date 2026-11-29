package hostapi

// ListVendorModels over a real host whose three vendor adapters run this test
// binary as the vendor CLI (FUG-125): the RPC maps each vendor's listing,
// rejects an unspecified vendor typed, and answers a refresh flag through.

import (
	"testing"

	"connectrpc.com/connect"

	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

func listVendorModels(t *testing.T, vh *vendorHost, vendor vendorsv1.Vendor, refresh bool) *vendorsv1.ListVendorModelsResponse {
	t.Helper()
	res, err := vh.vendors.ListVendorModels(t.Context(), connect.NewRequest(&vendorsv1.ListVendorModelsRequest{Vendor: vendor, Refresh: refresh}))
	if err != nil {
		t.Fatal(err)
	}
	return res.Msg
}

func TestListVendorModelsOnARealHost(t *testing.T) {
	t.Parallel()
	vh := startVendorHost(t, false)

	claude := listVendorModels(t, vh, vendorsv1.Vendor_VENDOR_CLAUDE, false)
	if len(claude.GetModels()) != 3 || claude.GetUnavailableReason() != "" || claude.GetRefreshing() {
		t.Fatalf("claude answer = %+v, want three models without a reason", claude.GetModels())
	}
	if got := claude.GetModels()[0]; got.GetId() != "default" || !got.GetIsDefault() || got.GetLabel() != "Default model" {
		t.Fatalf("claude models[0] = %+v, want the default alias entry with the marker", got)
	}

	codex := listVendorModels(t, vh, vendorsv1.Vendor_VENDOR_CODEX, false)
	if len(codex.GetModels()) != 1 || codex.GetUnavailableReason() != "" {
		t.Fatalf("codex answer = %+v, want the single model without a reason", codex.GetModels())
	}
	if got := codex.GetModels()[0]; got.GetId() != "gpt-listed" || !got.GetIsDefault() || got.GetLabel() != "Listed" {
		t.Fatalf("codex models[0] = %+v, want the listed entry with the marker", got)
	}

	agy := listVendorModels(t, vh, vendorsv1.Vendor_VENDOR_AGY, false)
	if len(agy.GetModels()) != 2 || agy.GetUnavailableReason() != "" {
		t.Fatalf("agy answer = %+v, want the two TSV rows without a reason", agy.GetModels())
	}
	if got := agy.GetModels()[0]; got.GetId() != "gemini-4-neon-high" || got.GetLabel() != "Gemini 4 Neon (High)" || got.GetIsDefault() {
		t.Fatalf("agy models[0] = %+v, want the first row without a marker", got)
	}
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
