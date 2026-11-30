package agy

import (
	"encoding/json"
	"testing"

	"github.com/syurodev/fugue/internal/vendor"
)

func TestPromptBlocksCarryImagesAndEmbeddedPDFs(t *testing.T) {
	t.Parallel()
	blocks := promptBlocks("read these", []vendor.Attachment{
		{Name: "a b.png", MediaType: "image/png", Data: []byte{1, 2, 3}},
		{Name: "spec.pdf", MediaType: "application/pdf", Data: []byte("%PDF")},
	})
	raw, err := json.Marshal(blocks)
	if err != nil {
		t.Fatal(err)
	}
	const want = `[{"type":"text","text":"read these"},` +
		`{"type":"image","data":"AQID","mimeType":"image/png"},` +
		`{"type":"resource","resource":{"uri":"attachment:///spec.pdf","mimeType":"application/pdf","blob":"JVBERg=="}}]`
	if string(raw) != want {
		t.Fatalf("blocks = %s\nwant     %s", raw, want)
	}
	if len(promptBlocks("hi", nil)) != 1 {
		t.Fatal("a text prompt changed shape")
	}
}
