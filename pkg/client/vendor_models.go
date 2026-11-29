package client

import (
	"context"
	"fmt"

	"connectrpc.com/connect"

	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// The unavailable reasons of a vendor model listing (FUG-125), mirrored from
// the Host API contract.
const (
	ModelUnavailableNotInstalled = "not_installed"
	ModelUnavailableLoggedOut    = "logged_out"
	ModelUnavailableUnsupported  = "listing_unsupported"
	ModelUnavailableTimeout      = "timeout"
	ModelUnavailableFailed       = "failed"
)

// VendorModel is one model of a vendor's own listing. ID and Label are vendor
// data passed through; the host never logs them.
type VendorModel struct {
	ID        string
	Label     string
	IsDefault bool
}

// VendorModels is the answer of ListVendorModels. Models is the vendor's
// list; UnavailableReason is empty when it is available, and one of the
// ModelUnavailable constants otherwise.
type VendorModels struct {
	Models            []VendorModel
	UnavailableReason string
	// Refreshing is true when the answer came from the host cache and a
	// fresh listing is running; call again to pick its result up.
	Refreshing bool
}

// ListVendorModels reads the model list a vendor itself reports (FUG-125).
// accountID empty is the vendor's default account. The host caches per
// vendor and account: an unavailable vendor answers its reason without a
// listing, and a stale cache answers at once while a fresh listing runs.
func (c *Client) ListVendorModels(ctx context.Context, vendor, accountID string, refresh bool) (VendorModels, error) {
	res, err := vendorsv1connect.NewVendorServiceClient(c.hc, c.base).ListVendorModels(ctx,
		connect.NewRequest(&vendorsv1.ListVendorModelsRequest{
			Vendor: vendorProto(vendor), AccountId: accountID, Refresh: refresh,
		}))
	if err != nil {
		return VendorModels{}, fmt.Errorf("list the vendor models: %w", err)
	}
	out := VendorModels{
		UnavailableReason: res.Msg.GetUnavailableReason(),
		Refreshing:        res.Msg.GetRefreshing(),
	}
	for _, m := range res.Msg.GetModels() {
		out.Models = append(out.Models, VendorModel{ID: m.GetId(), Label: m.GetLabel(), IsDefault: m.GetIsDefault()})
	}
	return out, nil
}
