package transcript

import (
	"slices"
	"strings"
	"testing"
	"unicode/utf8"
)

func TestStripANSIKeepsColourAndBold(t *testing.T) {
	t.Parallel()
	text, spans := StripANSI("ok \x1b[1;32mgreen bold\x1b[0m and \x1b[91mbright red\x1b[39m\nnext \x1b[2mdim\x1b[22m")
	if text != "ok green bold and bright red\nnext dim" {
		t.Fatalf("text = %q", text)
	}
	want := []TerminalSpan{
		{Start: 3, End: 13, FG: 3, Bold: true},
		{Start: 18, End: 28, FG: 2},
		{Start: 34, End: 37, Dim: true},
	}
	if !slices.Equal(spans, want) {
		t.Fatalf("spans = %+v, want %+v", spans, want)
	}
}

func TestStripANSIDropsEverythingElse(t *testing.T) {
	t.Parallel()
	cases := map[string]string{
		"no escapes":                    "no escapes",
		"a\r\nb":                        "a\nb",
		"\x1b]0;title\x07shown":         "shown",
		"\x1b]8;;http://x\x1b\\link":    "link",
		"\x1b[2Kcleared \x1b[1Aup":      "cleared up",
		"\x1b[38;5;200mxterm\x1b[0m":    "xterm",
		"\x1b[38;2;1;2;3mtruecolor":     "truecolor",
		"cut\x1b[3":                     "cut",
		"cut\x1b":                       "cut",
		"\x1bcreset":                    "reset",
		"\x1b[38:2::1:2:3mcolon":        "colon",
		"\x1b[41mbackground is ignored": "background is ignored",
	}
	for in, want := range cases {
		got, spans := StripANSI(in)
		if got != want {
			t.Errorf("StripANSI(%q) = %q, want %q", in, got, want)
		}
		for _, span := range spans {
			if span.Start < 0 || span.End > len(got) || span.Start >= span.End {
				t.Errorf("StripANSI(%q) span %+v is out of range of %q", in, span, got)
			}
		}
	}
	if text, spans := StripANSI("\x1b[31m" + strings.Repeat("x\n", 3)); text != "x\nx\nx\n" || len(spans) != 3 {
		t.Fatalf("a span stops at each line: %q %+v", text, spans)
	}
}

func TestStripANSISkipsAWholeCharacterAfterEscape(t *testing.T) {
	t.Parallel()
	if got, _ := StripANSI("a\x1b\u00e9b"); got != "ab" || !utf8.ValidString(got) {
		t.Fatalf("got %q", got)
	}
}

func TestStripANSIBoundsTheSpans(t *testing.T) {
	t.Parallel()
	_, spans := StripANSI(strings.Repeat("\x1b[31mx\x1b[0m", maxTerminalSpans+50))
	if len(spans) != maxTerminalSpans {
		t.Fatalf("spans = %d", len(spans))
	}
}

func FuzzStripANSI(f *testing.F) {
	for _, seed := range []string{"", "plain", "\x1b[1;31mred\x1b[0m\n", "\x1b]0;t\x07x", "\x1b[38;5;1m", "\x1b[", "\x1b\x1b[m", "a\r\nb\x1b[2K", "a\x1b\u00e9b", "\x1b\U0001F600"} {
		f.Add(seed)
	}
	f.Fuzz(func(t *testing.T, in string) {
		text, spans := StripANSI(in)
		if utf8.ValidString(in) && !utf8.ValidString(text) {
			t.Fatalf("the text of %q is not UTF-8: %q", in, text)
		}
		if strings.IndexByte(text, escByte) >= 0 && strings.IndexByte(in, escByte) < 0 {
			t.Fatal("an escape appeared from nowhere")
		}
		prev := 0
		for _, span := range spans {
			if span.Start < prev || span.End > len(text) || span.Start >= span.End || span.FG < 0 || span.FG > 8 {
				t.Fatalf("span %+v of %q (text %q)", span, in, text)
			}
			prev = span.End
		}
	})
}
