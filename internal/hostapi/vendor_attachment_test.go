package hostapi

import (
	"fmt"
	"strings"
	"testing"

	"connectrpc.com/connect"

	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

func TestVendorAttachmentsMapsTheWireFilesWithoutChangingBytes(t *testing.T) {
	t.Parallel()
	got := vendorAttachments([]*vendorsv1.Attachment{{Name: attName, MediaType: attType, Data: []byte{1, 2}}})
	if len(got) != 1 || got[0].Name != attName || got[0].MediaType != attType || string(got[0].Data) != "\x01\x02" {
		t.Fatalf("attachments = %+v", got)
	}
	if len(vendorAttachments(nil)) != 0 {
		t.Fatal("no wire attachments must map to none")
	}
}

const (
	mib     = 1 << 20
	attName = "a.png"
	attType = "image/png"
)

func readySession(t *testing.T, v *vendorHost) string {
	t.Helper()
	stream := subscribeVendorSessions(t, v.host, nil)
	recv(t, stream)
	session := v.start(t, "att-start", v.workspaceWithRoot(t, t.TempDir()))
	awaitVendorState(t, stream, session.SessionId, "ready")
	return session.SessionId
}

func sendAttachments(t *testing.T, v *vendorHost, cmd, sessionID string, sizes ...int) error {
	t.Helper()
	atts := make([]*vendorsv1.Attachment, 0, len(sizes))
	for _, n := range sizes {
		atts = append(atts, &vendorsv1.Attachment{Name: attName, MediaType: attType, Data: make([]byte, n)})
	}
	_, err := v.vendors.Send(t.Context(), connect.NewRequest(&vendorsv1.SendRequest{
		CommandId: cmd, SessionId: sessionID, Text: "look", Attachments: atts,
	}))
	if err != nil {
		return fmt.Errorf("send with attachments: %w", err)
	}
	return nil
}

// TestSendCarriesAttachmentsOverTheWireWithinTheTurnCap runs the real handler:
// a 5 MiB image passes the read limit that every other vendor RPC keeps at
// 1 MiB, while an oversized request and an oversized total are refused with
// their own codes.
func TestSendCarriesAttachmentsOverTheWireWithinTheTurnCap(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	id := readySession(t, v)

	if err := sendAttachments(t, v, "att-5m", id, 5*mib); err != nil {
		t.Fatalf("a 5 MiB attachment was refused: %v", err)
	}
	// Past the Send read limit: refused on the wire.
	err := sendAttachments(t, v, "att-wire", id, 14*mib, 14*mib)
	if connect.CodeOf(err) != connect.CodeResourceExhausted {
		t.Fatalf("a request over the Send cap = %v, want resource_exhausted", err)
	}
	// Under the wire cap but over the 25 MiB turn total: refused by the service.
	err = sendAttachments(t, v, "att-total", id, 13*mib, 12*mib+512*1024)
	if connect.CodeOf(err) != connect.CodeInvalidArgument {
		t.Fatalf("a total over 25 MiB = %v, want invalid_argument", err)
	}
	// Every other vendor RPC keeps the 1 MiB read limit.
	_, err = v.vendors.Interrupt(t.Context(), connect.NewRequest(&vendorsv1.InterruptRequest{
		CommandId: strings.Repeat("x", 2*mib), SessionId: id,
	}))
	if connect.CodeOf(err) != connect.CodeResourceExhausted {
		t.Fatalf("a 2 MiB Interrupt = %v, want resource_exhausted", err)
	}
}
