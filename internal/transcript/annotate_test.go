package transcript

import (
	"fmt"
	"strings"
	"testing"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/urlpolicy"
)

const (
	kindRemote  = string(urlpolicy.KindRemote)
	kindBlocked = string(urlpolicy.KindBlocked)
	kindLocal   = string(urlpolicy.KindLocal)
)

// linkText holds one of every shape of link a message can carry.
const linkText = "See [the PR](https://github.com/o/r/pull/7 \"title\"), <https://linear.app/fugue/issue/FUG-1>, " +
	"https://example.com/a. Mail <mailto:dev@example.test> or [x](javascript:alert(1)) or [y](<https://a.test/b c>) " +
	"or (https://wrapped.test/p) or [![badge](https://img.test/b.svg)](https://docs.test/guide)."

// "target | kind | openable | public https | badge kind | badge label".
const linkVerdicts = `
https://github.com/o/r/pull/7 | web | true | true | pull-request | o/r#7
https://linear.app/fugue/issue/FUG-1 | web | true | true | linear | FUG-1
https://example.com/a | web | true | true | link | example.com/a
mailto:dev@example.test | mail | true | false |  | 
javascript:alert(1) | blocked | false | false |  | 
https://a.test/b c | web | false | false |  | 
https://wrapped.test/p | web | true | true | link | wrapped.test/p
https://docs.test/guide | web | true | true | link | docs.test/guide
`

func TestAnnotateTextFindsEveryLinkShape(t *testing.T) {
	t.Parallel()
	got := AnnotateText(linkText, false)
	lines := strings.Split(strings.TrimSpace(linkVerdicts), "\n")
	if len(got.Links) != len(lines) {
		t.Fatalf("links = %+v, want %d", got.Links, len(lines))
	}
	for i, line := range lines {
		want := strings.Split(line, " | ")
		link := got.Links[i]
		have := fmt.Sprint(link.URL, " | ", link.Kind, " | ", link.Openable, " | ", link.PublicHTTPS, " | ", link.BadgeKind, " | ", link.BadgeLabel)
		if strings.TrimRight(have, " |") != strings.TrimRight(strings.Join(want, " | "), " |") {
			t.Errorf("link %d = %q, want %q", i, have, line)
		}
	}
	if len(got.Images) != 1 || got.Images[0].Src != "https://img.test/b.svg" || !got.Images[0].Allowed || got.Images[0].Kind != kindRemote {
		t.Fatalf("an image inside a link: %+v", got.Images)
	}
}

func TestAnnotateTextImages(t *testing.T) {
	t.Parallel()
	text := "![a](https://example.com/a.png) ![b](https://127.0.0.1/b.png) ![c](http://example.com/c.png) " +
		"![d](./out/d.png) ![e](file:///tmp/e%20f.png) ![g](data:image/png;base64,AAAA) ![dup](https://example.com/a.png)"
	got := AnnotateText(text, false)
	const tip = "This image could not be shown"
	const loadTip = "This image is fetched from example.com through Fugue; that site learns your IP address and when you looked."
	want := []ImageAnnotation{
		{Src: "https://example.com/a.png", Kind: kindRemote, Allowed: true, FallbackLabel: "[image: a]", FallbackTooltip: tip, LoadLabel: "Load image from example.com", LoadTooltip: loadTip},
		{Src: "https://127.0.0.1/b.png", Kind: kindRemote, FallbackLabel: "[image: b]", FallbackTooltip: tip},
		{Src: "http://example.com/c.png", Kind: kindBlocked, FallbackLabel: "[image: c]", FallbackTooltip: tip},
		{Src: "./out/d.png", Kind: kindLocal, LocalPath: "./out/d.png", FallbackLabel: "[image: d · out/d.png]", FallbackTooltip: tip},
		{Src: "file:///tmp/e%20f.png", Kind: kindLocal, LocalPath: "/tmp/e f.png", FallbackLabel: "[image: e · …/tmp/e f.png]", FallbackTooltip: tip},
		{Src: "data:image/png;base64,AAAA", Kind: kindBlocked, FallbackLabel: "[image: g]", FallbackTooltip: tip},
	}
	if fmt.Sprint(got.Images) != fmt.Sprint(want) {
		t.Fatalf("images = %+v, want %+v", got.Images, want)
	}
	if len(got.Links) != 0 {
		t.Fatalf("image sources are not links: %+v", got.Links)
	}
}

func TestAnnotateTextFileRefsInCodeSpansOnly(t *testing.T) {
	t.Parallel()
	const main = "cmd/fugue/main.go:42"
	text := "Edit `" + main + "` and ``a/b.go`` but not `bun run check` or `https://x.test/a.ts`.\n" +
		"```go\n`ignored/in/fence.go` https://fenced.test/x ![f](./fenced.png)\n```\nAfter: `z/y.ts:3-9`"
	got := AnnotateText(text, false)
	if len(got.FileRefs) != 3 {
		t.Fatalf("file refs = %+v", got.FileRefs)
	}
	first := got.FileRefs[0]
	if first.Kind != FileRefCode || first.Path != "cmd/fugue/main.go" || first.Line != 42 || text[first.Start:first.End] != main || first.Text != main {
		t.Fatalf("first ref = %+v", first)
	}
	if last := got.FileRefs[2]; last.Path != "z/y.ts" || last.Line != 3 || last.LineEnd != 9 || text[last.Start:last.End] != "z/y.ts:3-9" {
		t.Fatalf("last ref = %+v", last)
	}
}

func TestAnnotateTextFenceHoldsNoLinkOrImage(t *testing.T) {
	t.Parallel()
	got := AnnotateText("```go\nhttps://fenced.test/x ![f](./fenced.png) `a/b.go`\n```\n~~~\n[x](https://t.test)\n~~~\n", false)
	if got != nil {
		t.Fatalf("a fenced block holds nothing: %+v", got)
	}
}

func TestAnnotateTextMentionsOnlyForUsers(t *testing.T) {
	t.Parallel()
	text := "see @src/a.ts:12 and mail a@b.com"
	if got := AnnotateText(text, false); got != nil {
		t.Fatalf("an assistant message has no mentions: %+v", got)
	}
	got := AnnotateText(text, true)
	if got == nil || len(got.FileRefs) != 1 {
		t.Fatalf("annotations = %+v", got)
	}
	ref := got.FileRefs[0]
	if ref.Kind != FileRefMention || ref.Path != "src/a.ts" || ref.Line != 12 || text[ref.Start:ref.End] != "@src/a.ts:12" {
		t.Fatalf("mention = %+v", ref)
	}
}

func TestAnnotateTextReadsOnlyMentionsOfAUserMessage(t *testing.T) {
	t.Parallel()
	text := "see https://example.com/a and [x](https://b.test) ![i](./a.png) `c/d.go` and @src/e.go"
	got := AnnotateText(text, true)
	if got == nil || len(got.Links) != 0 || len(got.Images) != 0 || len(got.FileRefs) != 1 || got.FileRefs[0].Kind != FileRefMention {
		t.Fatalf("a user message is plain text with mentions: %+v", got)
	}
	if AnnotateText("only https://example.com/a here", true) != nil {
		t.Fatal("a user message with no mention has no annotations")
	}
}

func TestAnnotateTextSortsFileRefsByStart(t *testing.T) {
	t.Parallel()
	got := AnnotateText("`a/b.go` text `c/d.go:2` more `e/f.go`", false)
	for i := 1; i < len(got.FileRefs); i++ {
		if got.FileRefs[i-1].Start >= got.FileRefs[i].Start {
			t.Fatalf("file refs are not in order: %+v", got.FileRefs)
		}
	}
}

func TestAnnotateTextCapsEveryKind(t *testing.T) {
	t.Parallel()
	var links, images, refs strings.Builder
	for i := range 200 {
		fmt.Fprintf(&links, "https://example.com/%d ", i)
		fmt.Fprintf(&images, "![i](https://example.com/%d.png) ", i)
		fmt.Fprintf(&refs, "`d/f%d.go` ", i)
	}
	got := AnnotateText(links.String()+images.String()+refs.String(), false)
	if len(got.Links) != maxLinkAnnotations || len(got.Images) != maxImageAnnotations || len(got.FileRefs) != maxFileRefAnnotations || !got.Truncated {
		t.Fatalf("caps: %d links, %d images, %d refs, truncated %v", len(got.Links), len(got.Images), len(got.FileRefs), got.Truncated)
	}
}

func TestAnnotateTextReadsAtMostALimitedText(t *testing.T) {
	t.Parallel()
	long := AnnotateText("https://example.com/"+strings.Repeat("a", maxTargetLen), false)
	if long == nil || len(long.Links) != 0 || !long.Truncated {
		t.Fatalf("an over-long target is dropped and flagged: %+v", long)
	}
	huge := strings.Repeat("x", maxAnnotatedText) + " https://past.example.com/ `a/b.go`"
	if got := AnnotateText(huge, false); got == nil || !got.Truncated || len(got.Links) != 0 || len(got.FileRefs) != 0 {
		t.Fatalf("text past the scan limit is not read: %+v", got)
	}
	if AnnotateText("plain words only", true) != nil || AnnotateText("", true) != nil {
		t.Fatal("text with nothing in it has no annotations")
	}
}

func TestProjectAnnotatesMessagesOnly(t *testing.T) {
	t.Parallel()
	items := []RowItem{
		{ID: "u", TurnID: turnA, Kind: UserMessage, Sequence: 1, View: RowView{Text: "look at @a/b.go:2 https://example.com/x"}},
		{ID: "t", TurnID: turnA, Kind: ToolCall, Sequence: 2, View: RowView{Text: "https://example.com/tool"}},
		{ID: "a", TurnID: turnA, Kind: AssistantMessage, Sequence: 3, View: RowView{Text: "done: `a/b.go`"}},
	}
	specs := Project(items, &ProjectOptions{}).Specs
	if got := specs["u"].Annotations; got == nil || len(got.Links) != 0 || len(got.FileRefs) != 1 {
		t.Fatalf("user annotations = %+v", got)
	}
	if got := specs["t"].Annotations; got != nil {
		t.Fatalf("a tool call is not a message: %+v", got)
	}
	if got := specs["a"].Annotations; got == nil || len(got.FileRefs) != 1 || got.FileRefs[0].Path != "a/b.go" {
		t.Fatalf("assistant annotations = %+v", got)
	}
}

func FuzzAnnotateText(f *testing.F) {
	for _, seed := range []string{linkText, "![a](<x y>) [b](c", "`a/b.go:1-2` @x/y.go:3", "```\n[x](y)", "[[[](((", "\\"} {
		f.Add(seed, true)
	}
	f.Fuzz(func(t *testing.T, text string, mentions bool) {
		got := AnnotateText(text, mentions)
		if got == nil {
			return
		}
		if len(got.Links) > maxLinkAnnotations || len(got.Images) > maxImageAnnotations || len(got.FileRefs) > maxFileRefAnnotations {
			t.Fatalf("a cap was exceeded: %+v", got)
		}
		assertImageWordingUTF8(t, got.Images)
		for _, ref := range got.FileRefs {
			if ref.Start < 0 || ref.End > len(text) || ref.Start > ref.End {
				t.Fatalf("range %d..%d is outside the %d-byte text", ref.Start, ref.End, len(text))
			}
		}
	})
}

func TestImageFallbackLabel(t *testing.T) {
	t.Parallel()
	cases := map[string]struct{ alt, kind, path, want string }{
		"no alt":        {"", kindRemote, "", "[image: no description]"},
		"local short":   {"shot", kindLocal, "a.png", "[image: shot · a.png]"},
		"local deep":    {"shot", kindLocal, "a/b/c/d.png", "[image: shot · …/c/d.png]"},
		"local rooted":  {"", kindLocal, "/x.png", "[image: no description · …/x.png]"},
		"windows slash": {"w", kindLocal, `C:\a\b\c.png`, "[image: w · …/b/c.png]"},
		"long tail":     {"l", kindLocal, "dir/" + strings.Repeat("x", 60), "[image: l · dir/" + strings.Repeat("x", 43) + "…]"},
		"alt folded":    {"two\nlines\t here", kindBlocked, "", "[image: two lines here]"},
		"alt bidi":      {"a\u202eb\u200bc\u2066d", kindRemote, "", "[image: abcd]"},
		"alt cut":       {strings.Repeat("é", 100), kindRemote, "", "[image: " + strings.Repeat("é", 60) + "…]"},
	}
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			if got := imageFallbackLabel(c.alt, c.kind, c.path); got != c.want {
				t.Fatalf("label = %q, want %q", got, c.want)
			}
		})
	}
}

func TestImageLoadWordingNamesTheHostOnly(t *testing.T) {
	t.Parallel()
	got := AnnotateText("![x](https://Img.Example.com:8443/p/a.png?token=SECRET#f) ![y](https://127.0.0.1/a.png) ![z](./a.png)", false)
	if len(got.Images) != 3 {
		t.Fatalf("images = %+v", got.Images)
	}
	if first := got.Images[0]; first.LoadLabel != "Load image from img.example.com" || strings.Contains(first.LoadLabel+first.LoadTooltip, "SECRET") || !strings.Contains(first.LoadTooltip, "img.example.com") {
		t.Fatalf("first = %+v", first)
	}
	for _, other := range got.Images[1:] {
		if other.LoadLabel != "" || other.LoadTooltip != "" {
			t.Fatalf("a refused or local image has no load wording: %+v", other)
		}
	}
}

func assertImageWordingUTF8(t *testing.T, images []ImageAnnotation) {
	t.Helper()
	for _, image := range images {
		if !utf8.ValidString(image.FallbackLabel) || !utf8.ValidString(image.LoadLabel) || !utf8.ValidString(image.LoadTooltip) {
			t.Fatalf("an image label is not UTF-8: %+v", image)
		}
	}
}
