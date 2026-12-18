package vendor

import (
	"strings"
	"testing"
)

// Ported from desktop/src/renderer/modules/session/composer/attachmentModel.test.ts.
// The UTF-8 and NUL-byte check of a text file needs its bytes, so it stays in
// CheckAttachments at Send.

func fullCap() *Capability { return &Capability{ImageInput: true, FileInput: true} }
func textCap() *Capability { return &Capability{} }

func TestNormalizeAttachmentMediaType(t *testing.T) {
	t.Parallel()
	cases := []struct{ file, raw, want string }{
		{"shot.png", mediaPNG, mediaPNG},
		{"spec.pdf", mediaPDF, mediaPDF},
		{"data.json", "application/json; charset=utf-8", mediaText},
		{"main.go", "", mediaText},
		{"notes.md", "application/octet-stream", mediaText},
		{"archive.zip", mediaZip, mediaZip},
		{"README", "", ""},
		{"x.png", "IMAGE/PNG", mediaPNG},
		{"x.txt", mediaMarkdown, mediaMarkdown},
	}
	for _, tc := range cases {
		if got := NormalizeAttachmentMediaType(tc.file, tc.raw); got != tc.want {
			t.Errorf("NormalizeAttachmentMediaType(%q, %q) = %q, want %q", tc.file, tc.raw, got, tc.want)
		}
	}
}

func TestAttachmentKindOfNormalizedTypes(t *testing.T) {
	t.Parallel()
	cases := map[string]AttachmentKind{
		"image/webp": AttachmentImage, mediaPDF: AttachmentPDF, mediaMarkdown: AttachmentText, mediaZip: AttachmentUnknown,
	}
	for mt, want := range cases {
		if got := (&Attachment{MediaType: mt}).Kind(); got != want {
			t.Errorf("Kind(%q) = %v, want %v", mt, got, want)
		}
	}
}

func TestCheckAttachmentCandidatesLimits(t *testing.T) {
	t.Parallel()
	one := func(c *Capability, name, mt string, size int64) string {
		return CheckAttachmentCandidates([]AttachmentCandidate{{Name: name, MediaType: mt, Size: size}}, c)[0].Err
	}
	cases := []struct {
		name string
		got  string
		want string
	}{
		{"image on a text-only vendor", one(textCap(), "a.png", mediaPNG, 100), "image"},
		{"pdf on a text-only vendor", one(textCap(), "a.pdf", mediaPDF, 100), "PDF"},
		{wordEmpty, one(fullCap(), "empty.txt", mediaText, 0), wordEmpty},
		{"unsupported", one(fullCap(), "bin.exe", "application/octet-stream", 100), "unsupported"},
		{"text over the inline limit", one(fullCap(), "huge.txt", mediaText, MaxInlineTextBytes+1), "text attachment limit"},
		{"file over the size limit", one(fullCap(), "huge.png", mediaPNG, MaxAttachmentBytes+1), "file size limit"},
		{"accepted", one(fullCap(), "ok.png", mediaPNG, 1024), ""},
	}
	for _, tc := range cases {
		if tc.want == "" && tc.got != "" || !strings.Contains(tc.got, tc.want) {
			t.Errorf("%s: error = %q, want it to contain %q", tc.name, tc.got, tc.want)
		}
	}
	if got := one(fullCap(), "huge.txt", mediaText, MaxInlineTextBytes+1); got != `"huge.txt" exceeds the 512 KB text attachment limit.` {
		t.Errorf("message = %q", got)
	}
}

func TestCheckAttachmentCandidatesCountAndTotal(t *testing.T) {
	t.Parallel()
	many := make([]AttachmentCandidate, 0, MaxAttachments+1)
	for range MaxAttachments + 1 {
		many = append(many, AttachmentCandidate{Name: "x.txt", MediaType: mediaText, Size: 10})
	}
	v := CheckAttachmentCandidates(many, fullCap())
	for i := range MaxAttachments {
		if v[i].Err != "" {
			t.Fatalf("file %d refused: %q", i, v[i].Err)
		}
	}
	if !strings.Contains(v[MaxAttachments].Err, "10") {
		t.Errorf("file past the limit: %q", v[MaxAttachments].Err)
	}

	total := CheckAttachmentCandidates([]AttachmentCandidate{
		{Name: "a.png", MediaType: mediaPNG, Size: MaxAttachmentBytes},
		{Name: "b.png", MediaType: mediaPNG, Size: MaxAttachmentTotalBytes - MaxAttachmentBytes + 1},
		{Name: "c.png", MediaType: mediaPNG, Size: MaxAttachmentTotalBytes - MaxAttachmentBytes},
	}, fullCap())
	if total[0].Err != "" || !strings.Contains(total[1].Err, "turn limit") {
		t.Fatalf("verdicts = %+v", total)
	}
	if total[2].Err != "" {
		t.Errorf("a refused file does not count against the next: %q", total[2].Err)
	}
}

func TestCheckAttachmentCandidatesReturnsSendValues(t *testing.T) {
	t.Parallel()
	v := CheckAttachmentCandidates([]AttachmentCandidate{{Name: "dir/hello.ts", MediaType: "", Size: 5}}, fullCap())[0]
	if v.Name != nameHello || v.MediaType != mediaText || v.Kind != AttachmentText || v.Err != "" {
		t.Fatalf("verdict = %+v", v)
	}
}

func TestFormatAttachmentSize(t *testing.T) {
	t.Parallel()
	cases := map[int64]string{512: "512 B", 2048: "2 KB", 3 << 20: "3.0 MB"}
	for n, want := range cases {
		if got := FormatAttachmentSize(n); got != want {
			t.Errorf("FormatAttachmentSize(%d) = %q, want %q", n, got, want)
		}
	}
}

func TestSanitizeAttachmentName(t *testing.T) {
	t.Parallel()
	cases := []struct{ raw, want string }{
		{"../../etc/passwd", "passwd"},
		{"C:\\temp\\evil\u202egnp.exe", "evilgnp.exe"},
		{"a\x00b\x1fc", nameABC},
		{"\u202e\n", "attachment"},
		{"  spaced.txt  ", "spaced.txt"},
		{"", "attachment"},
		{"a\u2066b\u2067c\u2068d\u2069e", "abcde"},
		{"x\u200ey\u200fz", "xyz"},
		{"del\x7fete", "delete"},
		{"zero\u200bwidth", "zerowidth"},
		{"\ufeffbom.txt", "bom.txt"},
		{"line\u2028sep\u2029.txt", "linesep.txt"},
	}
	for _, tc := range cases {
		if got := SanitizeAttachmentName(tc.raw); got != tc.want {
			t.Errorf("SanitizeAttachmentName(%q) = %q, want %q", tc.raw, got, tc.want)
		}
	}
	if got := SanitizeAttachmentName(strings.Repeat("x", 150)); len([]rune(got)) != maxAttachmentNameRunes {
		t.Errorf("long name has %d runes, want %d", len([]rune(got)), maxAttachmentNameRunes)
	}
	if got := SanitizeAttachmentName(strings.Repeat("é", 150)); len([]rune(got)) != maxAttachmentNameRunes {
		t.Errorf("long multi-byte name has %d runes, want %d", len([]rune(got)), maxAttachmentNameRunes)
	}
}

func TestUnavailableAttachmentVerdictsDoNotClaimAMissingCapability(t *testing.T) {
	t.Parallel()
	v := UnavailableAttachmentVerdicts([]AttachmentCandidate{{Name: "dir/shot.png", MediaType: mediaPNG, Size: 5}})
	if len(v) != 1 || v[0].Name != "shot.png" || v[0].Kind != AttachmentImage || v[0].Err != AttachmentUnavailable {
		t.Fatalf("verdicts = %+v", v)
	}
	if strings.Contains(v[0].Err, "support") {
		t.Fatalf("an unprobed vendor must not be said to lack support: %q", v[0].Err)
	}
}
