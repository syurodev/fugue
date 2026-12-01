package main

import (
	"fmt"
	"math/rand/v2"
	"strings"

	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
)

var words = strings.Fields(`the host session transcript turn item vendor runtime socket stream snapshot cursor
sequence revision approval workspace config vault token budget model reasoning tool call result diff
patch commit branch review failing test passes build lint format cache latency memory buffer window
frame queue worker process kernel store journal payload decode encode render list virtual scroll`)

func sentence(r *rand.Rand, n int) string {
	var b strings.Builder
	for i := 0; i < n; i++ {
		if i > 0 {
			b.WriteByte(' ')
		}
		b.WriteString(words[r.IntN(len(words))])
	}
	return b.String()
}

func markdown(r *rand.Rand, size int) string {
	var b strings.Builder
	for b.Len() < size {
		switch r.IntN(5) {
		case 0:
			fmt.Fprintf(&b, "## %s\n\n", sentence(r, 4))
		case 1:
			b.WriteString("```go\n")
			for i := 0; i < 3+r.IntN(10); i++ {
				fmt.Fprintf(&b, "\tif err := %s(ctx, %s); err != nil {\n\t\treturn fmt.Errorf(\"%s: %%w\", err)\n\t}\n", words[r.IntN(len(words))], words[r.IntN(len(words))], sentence(r, 2))
			}
			b.WriteString("```\n\n")
		case 2:
			for i := 0; i < 2+r.IntN(4); i++ {
				fmt.Fprintf(&b, "- %s\n", sentence(r, 6+r.IntN(8)))
			}
			b.WriteString("\n")
		default:
			fmt.Fprintf(&b, "%s. %s.\n\n", sentence(r, 12+r.IntN(20)), sentence(r, 8+r.IntN(12)))
		}
	}
	return b.String()
}

func toolOutput(r *rand.Rand, size int) string {
	var b strings.Builder
	for i := 0; b.Len() < size; i++ {
		fmt.Fprintf(&b, "%05d  ./internal/%s/%s.go:%d:%d: %s\n", i, words[r.IntN(len(words))], words[r.IntN(len(words))], r.IntN(900), r.IntN(80), sentence(r, 8))
	}
	return b.String()
}

func diff(r *rand.Rand, size int) string {
	var b strings.Builder
	fmt.Fprintf(&b, "diff --git a/internal/%s.go b/internal/%s.go\n--- a/internal/%s.go\n+++ b/internal/%s.go\n", words[r.IntN(9)], words[r.IntN(9)], words[r.IntN(9)], words[r.IntN(9)])
	for b.Len() < size {
		fmt.Fprintf(&b, "@@ -%d,7 +%d,8 @@ func %s()\n", r.IntN(500), r.IntN(500), words[r.IntN(len(words))])
		for i := 0; i < 7; i++ {
			tag := []string{" ", "-", "+"}[r.IntN(3)]
			fmt.Fprintf(&b, "%s\t%s := %s(%s)\n", tag, words[r.IntN(len(words))], words[r.IntN(len(words))], words[r.IntN(len(words))])
		}
	}
	return b.String()
}

// itemFor builds the deterministic i-th durable item. Sizes follow a long
// tail: most are small, tool output and diffs are up to ~8 KiB (the host
// truncates views, so no item is larger).
func itemFor(i int) *transcriptv1.TranscriptDurableItem {
	r := rand.New(rand.NewPCG(uint64(i), 42))
	it := &transcriptv1.TranscriptDurableItem{
		ItemId: fmt.Sprintf("it-%d", i), TurnId: fmt.Sprintf("turn-%d", i/12),
		Sequence: uint64(i + 1), Revision: 1, TurnOrigin: "user",
		Metadata: &transcriptv1.TranscriptMetadata{Origin: "vendor", Model: "model-x", Status: "completed", DurationMillis: int64(r.IntN(9000))},
		View:     &transcriptv1.TranscriptView{},
	}
	switch p := r.IntN(100); {
	case p < 15:
		it.Kind = transcriptv1.TranscriptKind_TRANSCRIPT_KIND_USER_MESSAGE
		it.View.Text = sentence(r, 10+r.IntN(60))
	case p < 45:
		it.Kind = transcriptv1.TranscriptKind_TRANSCRIPT_KIND_ASSISTANT_MESSAGE
		it.View.Text = markdown(r, 500+r.IntN(2500))
	case p < 55:
		it.Kind = transcriptv1.TranscriptKind_TRANSCRIPT_KIND_REASONING
		it.View.Text = sentence(r, 40+r.IntN(120))
	case p < 75:
		it.Kind = transcriptv1.TranscriptKind_TRANSCRIPT_KIND_TOOL_CALL
		it.Metadata.Tool = "bash"
		size := 400 + r.IntN(2500)
		if r.IntN(10) == 0 {
			size = 8000
			it.View.Truncated = true
			it.View.OmittedBytes = uint32(r.IntN(900000))
		}
		it.View.Text = toolOutput(r, size)
		it.View.Input = "go test ./internal/" + words[r.IntN(len(words))]
	case p < 90:
		it.Kind = transcriptv1.TranscriptKind_TRANSCRIPT_KIND_FILE_CHANGE
		it.Metadata.LinesAdded, it.Metadata.LinesRemoved = int64(r.IntN(80)), int64(r.IntN(40))
		it.View.Text = diff(r, 500+r.IntN(3500))
		it.View.Files = []*transcriptv1.TranscriptFileSummary{{Header: "internal/x.go", Added: 3, Removed: 1}}
	default:
		it.Kind = transcriptv1.TranscriptKind_TRANSCRIPT_KIND_COMMAND
		it.View.Text = toolOutput(r, 200+r.IntN(1200))
	}
	return it
}

func jsonBlob(size int) []byte {
	r := rand.New(rand.NewPCG(7, 7))
	var b strings.Builder
	b.Grow(size + 256)
	b.WriteString(`{"events":[`)
	for i := 0; b.Len() < size-4; i++ {
		if i > 0 {
			b.WriteByte(',')
		}
		fmt.Fprintf(&b, `{"i":%d,"kind":"tool","text":%q}`, i, sentence(r, 24))
	}
	b.WriteString(`]}`)
	return []byte(b.String())
}
