package hostapi

import (
	"testing"

	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

func TestVendorAttachmentsMapsTheWireFilesWithoutChangingBytes(t *testing.T) {
	t.Parallel()
	got := vendorAttachments([]*vendorsv1.Attachment{{Name: "a.png", MediaType: "image/png", Data: []byte{1, 2}}})
	if len(got) != 1 || got[0].Name != "a.png" || got[0].MediaType != "image/png" || string(got[0].Data) != "\x01\x02" {
		t.Fatalf("attachments = %+v", got)
	}
	if len(vendorAttachments(nil)) != 0 {
		t.Fatal("no wire attachments must map to none")
	}
}
