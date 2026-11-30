package client_test

// The ListVendorModels client mapping (FUG-125): the vendor name mints the
// wire enum, account and refresh reach the host, and the answer maps models,
// the unavailable reason and the refresh flag through.

import (
	"context"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/pkg/client"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

func (f *vendorFake) ListVendorModels(_ context.Context, req *connect.Request[vendorsv1.ListVendorModelsRequest]) (*connect.Response[vendorsv1.ListVendorModelsResponse], error) {
	f.mu.Lock()
	f.modelsReq = req.Msg
	f.mu.Unlock()
	return connect.NewResponse(f.modelsAnswer), nil
}

func TestListVendorModelsMapsTheModels(t *testing.T) {
	t.Parallel()
	fake := &vendorFake{modelsAnswer: &vendorsv1.ListVendorModelsResponse{
		Models: []*vendorsv1.VendorModel{
			{Id: "m-1", Label: "One", IsDefault: true},
			{Id: "m-2", Label: "Two"},
		},
	}}
	c := serveVendorFake(t, fake)

	got, err := c.ListVendorModels(testCtx(t), client.VendorClaude, "", false)
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Models) != 2 || got.UnavailableReason != "" || got.Refreshing {
		t.Fatalf("got = %+v, want the two mapped models", got)
	}
	if got.Models[0].ID != "m-1" || got.Models[0].Label != "One" || !got.Models[0].IsDefault || got.Models[1].IsDefault {
		t.Fatalf("models = %+v", got.Models)
	}

	fake.mu.Lock()
	req := fake.modelsReq
	fake.mu.Unlock()
	if req.GetVendor() != vendorsv1.Vendor_VENDOR_CLAUDE || req.GetAccountId() != "" || req.GetRefresh() {
		t.Fatalf("request = %+v, want the claude enum with the default account and no refresh", req)
	}
}

func TestListVendorModelsMapsTheUnavailableState(t *testing.T) {
	t.Parallel()
	fake := &vendorFake{modelsAnswer: &vendorsv1.ListVendorModelsResponse{
		UnavailableReason: client.ModelUnavailableLoggedOut, Refreshing: true,
	}}
	c := serveVendorFake(t, fake)

	got, err := c.ListVendorModels(testCtx(t), client.VendorCodex, "acc-1", true)
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Models) != 0 || got.UnavailableReason != client.ModelUnavailableLoggedOut || !got.Refreshing {
		t.Fatalf("got = %+v, want the logged-out reason with the refresh flag", got)
	}

	fake.mu.Lock()
	req := fake.modelsReq
	fake.mu.Unlock()
	if req.GetVendor() != vendorsv1.Vendor_VENDOR_CODEX || req.GetAccountId() != "acc-1" || !req.GetRefresh() {
		t.Fatalf("request = %+v, want the codex enum with the account and the refresh", req)
	}
}

var _ vendorsv1connect.VendorServiceHandler = (*vendorFake)(nil)
