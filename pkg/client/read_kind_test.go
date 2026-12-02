package client_test

import (
	"testing"

	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/pkg/client"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
)

// TestUnknownItemKindKeepsItsWireValue pins that proto3's open enums survive
// the client's mapping: a kind the proto does not name is carried as its
// numeric wire value, on the RPC read and on the topic decoders alike, and is
// never collapsed to unspecified.
func TestUnknownItemKindKeepsItsWireValue(t *testing.T) {
	t.Parallel()
	ctx := testCtx(t)
	const wireKind = transcriptv1.TranscriptKind(99)
	socket := serveReadHost(t, &readHandler{itemKind: wireKind})
	c := dialApp(t, socket)
	items, _, err := c.TranscriptPage(ctx, "s1", 0, 0)
	if err != nil {
		t.Fatal(err)
	}
	if len(items) != 1 {
		t.Fatalf("page has %d items, want 1", len(items))
	}
	if got := items[0].Kind; got != "99" {
		t.Fatalf("unknown kind = %q, want the decimal wire value 99", got)
	}

	// The topic decoders carry the same raw value.
	payload, err := proto.Marshal(&transcriptv1.TranscriptItemEvent{ItemId: "i2", Kind: wireKind})
	if err != nil {
		t.Fatal(err)
	}
	item, err := client.DecodeTranscriptItem(payload)
	if err != nil {
		t.Fatal(err)
	}
	if got := item.Kind; got != "99" {
		t.Fatalf("topic item kind = %q, want the decimal wire value 99", got)
	}
}

// TestTranscriptPageCarriesHasMore pins that the host's has_more reaches the
// caller, and that a host that omits the field reads as false.
func TestTranscriptPageCarriesHasMore(t *testing.T) {
	t.Parallel()
	ctx := testCtx(t)
	for _, want := range []bool{true, false} {
		socket := serveReadHost(t, &readHandler{page: &transcriptv1.TranscriptPageResponse{
			Entries: []*transcriptv1.TranscriptEntry{{ItemId: "i1"}}, HasMore: want,
		}})
		c := dialApp(t, socket)
		_, hasMore, err := c.TranscriptPage(ctx, "s1", 0, 0)
		if err != nil {
			t.Fatal(err)
		}
		if hasMore != want {
			t.Fatalf("has_more = %v, want %v", hasMore, want)
		}
	}
}
