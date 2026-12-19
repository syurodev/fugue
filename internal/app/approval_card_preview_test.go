package app

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestCardPreview(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name, detail, body string
		want               CardPreview
	}{
		{displayKeyCommand, `{"command":"ls -la","timeout":5,"x":1}`, "", CardPreview{Text: "ls -la", Language: "sh", FullInputIsDetail: true, HiddenFieldCount: 2}},
		{"file_path", `{"file_path":"/a/b","content":"c"}`, "", CardPreview{Text: "/a/b", Language: CardLangText, FullInputIsDetail: true, HiddenFieldCount: 1}},
		{"command wins over file_path", `{"file_path":"/a","command":"x"}`, "", CardPreview{Text: "x", Language: "sh", FullInputIsDetail: true, HiddenFieldCount: 1}},
		{"blank command falls to file_path", `{"command":"  ","file_path":"/a"}`, "", CardPreview{Text: "/a", Language: CardLangText, FullInputIsDetail: true, HiddenFieldCount: 1}},
		{"no known key is json", `{"url":"x"}`, "", CardPreview{Text: `{"url":"x"}`, Language: "json"}},
		{"non-string command is json", `{"command":5}`, "", CardPreview{Text: `{"command":5}`, Language: "json"}},
		{"array is text", `[1]`, "", CardPreview{Text: `[1]`, Language: CardLangText}},
		{"null is text", `null`, "", CardPreview{Text: `null`, Language: CardLangText}},
		{"not json is text", `rm -rf x`, "", CardPreview{Text: `rm -rf x`, Language: CardLangText}},
		{"body when no detail", "", tPlan, CardPreview{Text: tPlan, Language: CardLangText}},
		{"nothing", "", "", CardPreview{Language: CardLangText}},
	}
	for _, tc := range cases {
		if got := cardPreview(tc.detail, tc.body); got != tc.want {
			t.Errorf("%s: got %+v, want %+v", tc.name, got, tc.want)
		}
	}
}

func TestCardPreviewHiddenCharacters(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name, in, want string
		hidden         bool
		jsonWant       string // the preview of the same text as a JSON string field, when it differs
		jsonHidden     bool
	}{
		{name: "bidi override", in: "echo \u202e txt.sh", want: `echo \u{202E} txt.sh`, hidden: true},
		{name: "bidi isolate", in: "a\u2066b\u2069", want: `a\u{2066}b\u{2069}`, hidden: true},
		{name: "zero width space", in: "l\u200bs", want: `l\u{200B}s`, hidden: true},
		{name: "zwj and bom", in: "a\u200d\ufeffb", want: `a\u{200D}\u{FEFF}b`, hidden: true},
		{name: "word joiner", in: "a\u2060b", want: `a\u{2060}b`, hidden: true},
		{name: "c1 control", in: "a\u009bb", want: `a\u{9B}b`, hidden: true},
		{name: "c0 and del", in: "a\x00\x1b\x7fb", want: `a\u{0}\u{1B}\u{7F}b`, hidden: true},
		{name: "cr escaped", in: "a\rb", want: `a\u{D}b`, hidden: true},
		{name: "line separator", in: "a\u2028b", want: `a\u{2028}b`, hidden: true},
		{name: "hangul filler", in: "a\u3164b", want: `a\u{3164}b`, hidden: true},
		{name: "variation selector 16", in: "a\ufe0fb", want: `a\u{FE0F}b`, hidden: true},
		{name: "variation selector supplement", in: "a\U000E0100b", want: `a\u{E0100}b`, hidden: true},
		{name: "mongolian variation selector", in: "a\u180bb", want: `a\u{180B}b`, hidden: true},
		{name: "khmer inherent vowel", in: "a\u17b4b", want: `a\u{17B4}b`, hidden: true},
		{name: "unassigned default ignorable", in: "a\u2065b", want: `a\u{2065}b`, hidden: true},
		{name: "tag character", in: "a\U000E0041b", want: `a\u{E0041}b`, hidden: true},
		{name: "braille blank", in: "a\u2800b", want: `a\u{2800}b`, hidden: true},
		{name: "no-break space", in: "a\u00a0b", want: `a\u{A0}b`, hidden: true},
		{name: "ideographic space", in: "a\u3000b", want: `a\u{3000}b`, hidden: true},
		{name: "private use", in: "a\ue000b", want: `a\u{E000}b`, hidden: true},
		{name: "unassigned", in: "a\u0378b", want: `a\u{378}b`, hidden: true},
		{name: "invalid utf8", in: "a\xffb", want: `a\x{FF}b`, hidden: true, jsonWant: "a\ufffdb"},
		{name: "newline and tab kept", in: "a\n\tb", want: "a\n\tb"},
		{name: "plain text kept", in: "echo héllo 日本 ✓ 😀", want: "echo héllo 日本 ✓ 😀"},
	}
	for _, tc := range cases {
		raw := cardPreview(tc.in, "")
		if raw.Text != tc.want || raw.HasHiddenCharacters != tc.hidden {
			t.Errorf("%s raw: %q hidden=%v, want %q/%v", tc.name, raw.Text, raw.HasHiddenCharacters, tc.want, tc.hidden)
		}
		enc, err := json.Marshal(map[string]string{displayKeyCommand: tc.in})
		if err != nil {
			t.Fatal(err)
		}
		wantJSON, hiddenJSON := tc.want, tc.hidden
		if tc.jsonWant != "" {
			wantJSON, hiddenJSON = tc.jsonWant, tc.jsonHidden
		}
		viaJSON := cardPreview(string(enc), "")
		if viaJSON.Text != wantJSON || viaJSON.HasHiddenCharacters != hiddenJSON {
			t.Errorf("%s json: %q hidden=%v, want %q/%v", tc.name, viaJSON.Text, viaJSON.HasHiddenCharacters, wantJSON, hiddenJSON)
		}
	}
	// A hidden character elsewhere in the input flags the card and escapes the full input.
	p := cardPreview("{\"command\":\"ok\",\"note\":\"a\u202eb\"}", "")
	if p.Text != "ok" || !p.HasHiddenCharacters || p.FullInputIsDetail || !strings.Contains(p.FullInput, `a\u{202E}b`) {
		t.Fatalf("full input not escaped: %+v", p)
	}
}

func TestCardPreviewCaps(t *testing.T) {
	t.Parallel()
	long := strings.Repeat("a", 100_000)
	p := cardPreview(`{"command":"`+long+`"}`, "")
	if len(p.Text) != CardPreviewMaxBytes || !p.TextTruncated || p.HasHiddenCharacters || p.FullInput != "" || !p.FullInputIsDetail {
		t.Fatalf("long command: len=%d %+v", len(p.Text), p.TextTruncated)
	}
	// Escaping inflates 3 bytes to 8; the cap holds and never cuts an escape.
	out, hidden, trunc := escapeInvisible(strings.Repeat("\u202e", 5000), CardPreviewMaxBytes)
	if len(out) > CardPreviewMaxBytes || !hidden || !trunc || !strings.HasSuffix(out, "}") {
		t.Fatalf("inflation cap: len=%d trunc=%v", len(out), trunc)
	}
	// The worst case for the full input: C0 controls up to the detail cap.
	full, _, trunc := escapeInvisible(strings.Repeat("\x01", 256<<10), CardFullInputMaxBytes)
	if len(full) > CardFullInputMaxBytes || !trunc {
		t.Fatalf("full cap: %d %v", len(full), trunc)
	}
}

func TestCardPreviewFallbackOverTheCutKeepsTheRest(t *testing.T) {
	t.Parallel()
	detail := `{"url":"` + strings.Repeat("a", 3*CardPreviewMaxBytes) + "\u202e" + `"}`
	p := cardPreview(detail, "")
	if !p.TextTruncated || len(p.Text) != CardPreviewMaxBytes || p.Language != CardLangJSON {
		t.Fatalf("text: %d %+v", len(p.Text), p.TextTruncated)
	}
	if !p.HasHiddenCharacters {
		t.Fatal("a hidden character after the cut must still flag the card")
	}
	if p.FullInput == "" || !strings.HasSuffix(p.FullInput, `\u{202E}"}`) || p.FullInputIsDetail {
		t.Fatalf("full input must carry what the text cut: len=%d", len(p.FullInput))
	}
}

func TestCardPreviewFullInputVariants(t *testing.T) {
	t.Parallel()
	// Truncated but clean: the client shows detail, nothing is duplicated.
	clean := cardPreview(`{"url":"`+strings.Repeat("a", 3*CardPreviewMaxBytes)+`"}`, "")
	if !clean.TextTruncated || clean.FullInput != "" || !clean.FullInputIsDetail || clean.HasHiddenCharacters {
		t.Fatalf("clean long detail: %+v", clean)
	}
	// A body past the cut has no detail to point at: its escaped text is carried.
	body := cardPreview("", strings.Repeat("b", 2*CardPreviewMaxBytes))
	if !body.TextTruncated || len(body.FullInput) != 2*CardPreviewMaxBytes || body.FullInputIsDetail {
		t.Fatalf("long body: %+v", body.TextTruncated)
	}
	// Past the full cap, it is cut and flagged.
	huge := cardPreview(`{"url":"`+strings.Repeat("a", 2*CardFullInputMaxBytes)+`"}`, "")
	if !huge.FullInputTruncated || len(huge.FullInput) != CardFullInputMaxBytes || huge.FullInputIsDetail {
		t.Fatalf("huge: %d %+v", len(huge.FullInput), huge.FullInputTruncated)
	}
}

func TestCardPreviewEscapedControlsInsideJSON(t *testing.T) {
	t.Parallel()
	cases := []struct{ name, detail, wantFull string }{
		// A control sequence written as a JSON escape decodes to ESC and CR.
		{"control in a value", `{"command":"make","cwd":"/repo\u001b[2K\r/tmp"}`, `{"command":"make","cwd":"/repo\u{1B}[2K\u{D}/tmp"}`},
		{"bidi in a key", `{"command":"ls","a\u202eb":1,"n":[1,true,null,{"k":"v"}]}`, `{"command":"ls","a\u{202E}b":1,"n":[1,true,null,{"k":"v"}]}`},
		{"no display key", `{"url":"a\u200bb"}`, `{"url":"a\u{200B}b"}`},
	}
	for _, tc := range cases {
		p := cardPreview(tc.detail, "")
		if !p.HasHiddenCharacters || p.FullInputIsDetail || p.FullInput != tc.wantFull {
			t.Errorf("%s: %+v, want full %q", tc.name, p, tc.wantFull)
		}
	}
	// A clean JSON stays the detail.
	if p := cardPreview(`{"command":"ls","n":[1,"é"]}`, ""); p.HasHiddenCharacters || !p.FullInputIsDetail || p.FullInput != "" {
		t.Fatalf("clean json: %+v", p)
	}
}

func TestCardPreviewEscapesStrongRightToLeftCharacters(t *testing.T) {
	t.Parallel()
	// A command with Hebrew: escaped in the text, flagged, and the detail is no longer shown as is.
	p := cardPreview(`{"command":"mv א ב"}`, "")
	if p.Text != `mv \u{5D0} \u{5D1}` || !p.HasRTLCharacters || p.HasHiddenCharacters || p.FullInputIsDetail {
		t.Errorf("hebrew command: %+v", p)
	}
	if p.FullInput != `{"command":"mv \u{5D0} \u{5D1}"}` {
		t.Errorf("hebrew full input: %q", p.FullInput)
	}
}

func TestCardPreviewEscapesArabicInAJSONKey(t *testing.T) {
	t.Parallel()
	p := cardPreview(`{"مفتاح":"v","command":"ls"}`, "")
	if !p.HasRTLCharacters || p.FullInputIsDetail || !strings.Contains(p.FullInput, `\u{645}`) || strings.ContainsRune(p.FullInput, 'م') {
		t.Errorf("arabic key: %+v", p)
	}
}

func TestCardPreviewKeepsLeftToRightTextAndFindsRightToLeftInPlainText(t *testing.T) {
	t.Parallel()
	p := cardPreview(`echo hi א`, "")
	if p.Text != `echo hi \u{5D0}` || !p.HasRTLCharacters {
		t.Errorf("mixed line: %+v", p)
	}
	p = cardPreview(`{"command":"ls -la /tmp && echo é ü 日本"}`, "")
	if p.HasRTLCharacters || p.Text != "ls -la /tmp && echo é ü 日本" || !p.FullInputIsDetail {
		t.Errorf("ltr text changed: %+v", p)
	}
}

func TestCardPreviewScansPastTheCutForRightToLeft(t *testing.T) {
	t.Parallel()
	long := strings.Repeat("a", CardPreviewMaxBytes+10) + "א"
	if p := cardPreview(long, ""); !p.HasRTLCharacters || !p.TextTruncated || strings.ContainsRune(p.FullInput, 'א') {
		t.Errorf("rtl past the cut: flag %v truncated %v", p.HasRTLCharacters, p.TextTruncated)
	}
}

func TestEscapeTextLeavesRightToLeftAloneWhenNotAsked(t *testing.T) {
	t.Parallel()
	if out, hidden, trunc := escapeInvisible("שלום", 100); out != "שלום" || hidden || trunc {
		t.Errorf("title and prompt are not escaped: %q %v %v", out, hidden, trunc)
	}
	if out, _, rtl, _ := escapeText("ab שלום", 100, true); out != `ab \u{5E9}\u{5DC}\u{5D5}\u{5DD}` || !rtl {
		t.Errorf("escaped: %q %v", out, rtl)
	}
}

func TestApprovalCardFlagsCoverVendorExplanations(t *testing.T) {
	t.Parallel()
	v := relayedView(opt("always", "Always allow mv א ב", "Always allow mv א ב"))
	c := BuildApprovalCard(&v)
	var got CardAction
	for _, a := range c.Actions {
		if a.OptionID == "always" {
			got = a
		}
	}
	if got.Explanation != `Always allow mv \u{5D0} \u{5D1}` || !c.HasRTLCharacters || c.HasHiddenCharacters {
		t.Errorf("explanation: %q rtl=%v hidden=%v", got.Explanation, c.HasRTLCharacters, c.HasHiddenCharacters)
	}
}

func TestApprovalCardFlagsCoverLabelsTitleAndSummary(t *testing.T) {
	t.Parallel()
	v := relayedView(opt("x", "ש\u202eb", ""))
	c := BuildApprovalCard(&v)
	if !c.HasRTLCharacters || !c.HasHiddenCharacters {
		t.Errorf("label of an unknown option: rtl=%v hidden=%v", c.HasRTLCharacters, c.HasHiddenCharacters)
	}
	v = relayedView()
	v.Tool, v.Summary = "ב", "Command: mv א"
	if c = BuildApprovalCard(&v); c.Title != `\u{5D1}` || c.Summary != `Command: mv \u{5D0}` || !c.HasRTLCharacters {
		t.Errorf("title and summary: %q %q %v", c.Title, c.Summary, c.HasRTLCharacters)
	}
	v = relayedView()
	if c = BuildApprovalCard(&v); c.HasRTLCharacters || c.HasHiddenCharacters {
		t.Errorf("a plain card carries no flags")
	}
}
