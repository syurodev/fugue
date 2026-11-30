package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// TestVendorServiceRefusesBadAttachmentsBeforeDelivery pins that the service
// checks what a client sent before the vendor session sees anything: the
// zero-value service has no sessions, so a delivery attempt would panic.
func TestVendorServiceRefusesBadAttachmentsBeforeDelivery(t *testing.T) {
	t.Parallel()
	svc := &VendorService{}
	cases := map[string][]vendor.Attachment{
		"unknown type": {{Name: "x.exe", MediaType: "application/x-msdownload", Data: []byte{1}}},
		"empty":        {{Name: "x.png", MediaType: "image/png"}},
	}
	for name, atts := range cases {
		for _, deliver := range []func() error{
			func() error {
				return svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: "c", SessionID: "s", Text: "hi", Attachments: atts})
			},
			func() error {
				return svc.Steer(t.Context(), testAppPrincipal, VendorInput{CommandID: "c", SessionID: "s", Text: "hi", Attachments: atts})
			},
		} {
			if got := errcode.CodeOf(deliver()); got != errcode.InvalidArgument {
				t.Errorf("%s: code = %q, want invalid_argument", name, got)
			}
		}
	}
}
