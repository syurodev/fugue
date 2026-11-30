package main

import (
	"testing"

	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/pkg/client"
)

// TestClientAttachmentLimitsMatchTheHost pins the copies: pkg/client cannot
// import internal packages, so its limits must equal the host's.
func TestClientAttachmentLimitsMatchTheHost(t *testing.T) {
	t.Parallel()
	if client.AttachmentMaxBytes != vendor.MaxAttachmentBytes || client.AttachmentMaxCount != vendor.MaxAttachments ||
		client.AttachmentMaxTotalBytes != vendor.MaxAttachmentTotalBytes {
		t.Fatal("pkg/client attachment limits drifted from internal/vendor")
	}
}
