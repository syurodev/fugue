package claude

import (
	"encoding/base64"
	"encoding/json"
	"testing"

	"github.com/syurodev/fugue/internal/vendor"
)

func TestEncodeUserMessageCarriesImagesAndPDFsAsBase64Blocks(t *testing.T) {
	t.Parallel()
	png := []byte{0x89, 'P', 'N', 'G'}
	pdf := []byte("%PDF-1.7")
	raw, err := encodeUserMessage("u1", "what is in these?", []vendor.Attachment{
		{Name: "shot.png", MediaType: "image/png", Data: png},
		{Name: "spec.pdf", MediaType: "application/pdf", Data: pdf},
	})
	if err != nil {
		t.Fatalf("encode: %v", err)
	}
	var msg struct {
		Message struct {
			Content []struct {
				Type   string `json:"type"`
				Text   string `json:"text"`
				Source struct {
					Type      string `json:"type"`
					MediaType string `json:"media_type"`
					Data      string `json:"data"`
				} `json:"source"`
			} `json:"content"`
		} `json:"message"`
	}
	if err := json.Unmarshal(raw, &msg); err != nil {
		t.Fatalf("the user message is not JSON: %v", err)
	}
	c := msg.Message.Content
	if len(c) != 3 || c[0].Type != contentTypeText || c[0].Text != "what is in these?" {
		t.Fatalf("content = %+v, want the text first", c)
	}
	if c[1].Type != "image" || c[1].Source.Type != "base64" || c[1].Source.MediaType != "image/png" ||
		c[1].Source.Data != base64.StdEncoding.EncodeToString(png) {
		t.Fatalf("image block = %+v", c[1])
	}
	if c[2].Type != "document" || c[2].Source.MediaType != "application/pdf" {
		t.Fatalf("pdf block = %+v, want a document block", c[2])
	}
}

func TestEncodeUserMessageTextOnlyIsUnchanged(t *testing.T) {
	t.Parallel()
	raw, err := encodeUserMessage("u1", "hello", nil)
	if err != nil {
		t.Fatal(err)
	}
	const want = `{"type":"user","uuid":"u1","message":{"role":"user","content":[{"type":"text","text":"hello"}]}}`
	if string(raw) != want {
		t.Fatalf("text message = %s, want %s", raw, want)
	}
}
