package codex

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/vendor"
)

func TestUserInputKeepsTextShapeAndAddsImageDataURLs(t *testing.T) {
	t.Parallel()
	raw, err := json.Marshal(NewUserInput("look", []vendor.Attachment{{Name: "a.png", MediaType: "image/png", Data: []byte{1, 2, 3}}}))
	if err != nil {
		t.Fatal(err)
	}
	const want = `[{"type":"text","text":"look","text_elements":[]},{"type":"image","url":"data:image/png;base64,AQID"}]`
	if string(raw) != want {
		t.Fatalf("input = %s, want %s", raw, want)
	}
	textOnly, err := json.Marshal(NewUserInput("hi", nil))
	if err != nil {
		t.Fatal(err)
	}
	if string(textOnly) != `[{"type":"text","text":"hi","text_elements":[]}]` {
		t.Fatalf("text-only input changed: %s", textOnly)
	}
	imageOnly := NewUserInput("", []vendor.Attachment{{Name: "a.png", MediaType: "image/png", Data: []byte{1}}})
	if len(imageOnly) != 1 || imageOnly[0].Type != "image" {
		t.Fatalf("an image-only prompt = %+v", imageOnly)
	}
}

func TestCodexRefusesAPDFBeforeAnythingIsSent(t *testing.T) {
	t.Parallel()
	pdf := []vendor.Attachment{{Name: "a.pdf", MediaType: "application/pdf", Data: []byte("%PDF")}}
	err := vendor.RequireNative(pdf, Capability())
	if err == nil || !strings.Contains(err.Error(), "file attachments") {
		t.Fatalf("codex accepted a PDF: %v", err)
	}
	if !Capability().ImageInput || Capability().FileInput {
		t.Fatalf("codex capability = %+v, want images but no native files", Capability())
	}
}
