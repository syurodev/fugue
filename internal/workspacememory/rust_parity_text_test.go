package workspacememory

import (
	"strings"
	"testing"
	"time"
)

type languageCase struct {
	Text string `json:"text"`
	OK   bool   `json:"ok"`
}

func TestLanguageVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	texts := []string{
		"",
		"Short note.",
		"The host checks every request before it runs the tool.",
		"Máy chủ kiểm tra mọi yêu cầu trước khi chạy công cụ.",
		"May chu kiem tra moi yeu cau truoc khi chay cong cu.",
		"Máy chủ kiểm tra. Mọi yêu cầu đều được ghi lại.",
		"The host checks each request. Máy chủ kiểm tra mọi yêu cầu trước khi chạy.",
		"The host checks each request. Máy chủ kiểm tra mọi yêu cầu trước khi chạy. Công cụ chỉ chạy khi được phép.",
		"サーバー は すべて の 要求 を 確認 します。 こと に して います",
		"Use `máy chủ kiểm tra mọi yêu cầu trước` when the host starts.",
		"Say \"máy chủ kiểm tra mọi yêu cầu trước khi chạy\" to the user.",
		"Say \"a \\\" quote máy chủ kiểm tra mọi yêu\" to the user.",
		"```\nmáy chủ kiểm tra mọi yêu cầu trước khi chạy công cụ\n```",
		"```never closed máy chủ kiểm tra mọi yêu cầu trước khi chạy",
		"`never closed máy chủ kiểm tra mọi yêu cầu trước khi chạy",
		"\"never closed máy chủ kiểm tra\nmọi yêu cầu đều được ghi lại đầy đủ",
		"xem https://example.com/a/b tệp internal/app/memory.go hàm CheckLanguage kiểu a::b con->trỏ",
		"gọi hostProcess runtimeState publishEvent snapshotCounts readRows closeRows",
		"ÉCOLE ÊTRE ÀÉÎ ÕŨ ĐẠI HỌC BÁCH KHOA; là trường lớn nhất ở đó.",
		"the a an is are was were máy chủ kiểm tra mọi yêu cầu trước khi chạy công cụ nhé bạn ơi",
		"İS THE ONE OF İN AND İT İS NOT THE END OF İT",
		"Η ΥΠΗΡΕΣΙΑ ΕΛΕΓΧΕΙ ΚΑΘΕ ΑΙΤΗΜΑ ΠΡΙΝ ΕΚΤΕΛΕΣΕΙ",
		"one two three four five six seven eight nine ten",
		"alpha beta gamma delta epsilon zeta eta theta iota",
		"alpha beta gamma delta epsilon zeta eta theta the",
		"a.b c.d e.f g.h i.j k.l m.n o.p",
		"12 34 56 78 90 12 34 56",
		"word1 word2 word3 word4 word5 word6 word7",
	}
	cases := make([]languageCase, 0, len(texts))
	for _, text := range texts {
		cases = append(cases, languageCase{Text: text, OK: CheckLanguage(text, 6, 0.60) == nil})
	}
	checkRustVector(t, "language.json", cases)
}

// trickyTexts are values a YAML encoder or decoder can get wrong.
func trickyTexts() []string {
	return []string{
		"", "plain words", "true", "True", "FALSE", "null", "Null", "~", "yes", "No", "on", "OFF", "y", "N", "<<",
		"123", "-1", "+12", "1.5", ".5", "1.", "1e5", "1e999", "-.5", "0x1F", "-0x1f", "0X10", "0b101", "0o17",
		"0b-1", "017", "09", "1_000", "0x", "12abc", "12345678901234567890123", "0xffffffffffffffff",
		"0x1ffffffffffffffff", ".nan", ".Inf", "-.INF", "+.inf", ".e5", "+", "-", ".", "=",
		"2026-01-02", "2026-1-2", "2026-13-02", "2026-02-29", "2024-02-29", "2026-01-02T03:04:05Z",
		"2026-01-02t03:04:05.5+07:00", "2026-1-2 3:4:5", "2026-01-02 25:00:00", "2026-01-02T03:04:05", "20260-01-02",
		"10:20", "1:20.5", "1:99", "10:20:30", "- item", "-item", "key: value", "a:b", "a :", "a:", "#x", "a #b",
		"a#b", "[x]", "a[x]", "{x}", "a, b", "'q'", "it's", "\"q\"", "say \"hi\"", "%x", "@x", "`x`", "|", "> x",
		"&a", "*a", "!t", "?", "? a", "?a", ":a", ": a", " lead", "trail ", "  both  ", "tab\there", "\tlead tab",
		"emoji 😀 here", "nbsp\u00a0x", "\ufeffbom", "mid\ufeffbom", "nel\u0085x", "ctrl\x01x", "del\x7fx", "nul\x00x",
		"c1\u0090x", "noncharacter\ufffex", "private\ue000x", "...", "---", "--- x", "...x", "back\\slash",
		"<html>&amp;", "Tiếng Việt có dấu", "中文标签", "æøå", "⟪untrusted⟫",
		"line1\nline2", "line1\nline2\n", "line1\n\n", "\n", "\n\n", "\nlead", " lead\nx", "x\r\ny", "x\ry", "x \ny",
		"x\n y", "x\n\ny", "x\t\ny", "- a\n- b", "emoji 😀\nline", "a\n```\nb", "Việt\nNam",
	}
}

type exportCase struct {
	Workspace string  `json:"workspace"`
	Entries   []Entry `json:"entries"`
	File      string  `json:"file"`
	// Decoded is what Go reads back, which is not always what it wrote.
	Decoded decodeCase `json:"decoded"`
}

func trickyEntry(n int, text string) Entry {
	single := strings.NewReplacer("\n", " ", "\r", " ").Replace(text)
	return Entry{
		ID: "mem-" + string(rune('a'+n%26)) + strings.Repeat("x", n/26), Kind: KindNote, Label: single, Summary: single,
		Body:     text + "\n<!-- /fugue:entry -->\n<!-- fugue:entry -->",
		Keywords: []string{text, "plain"},
		Anchors:  []Anchor{{RootName: single, RelPath: text, ContentHash: single}},
		Author:   AuthorAgent, Validity: ValidityInvalid, InvalidReason: text, SupersededBy: text,
		Revision: 7, UpdatedAt: time.UnixMilli(1_790_000_000_000 + int64(n)).UTC(),
	}
}

func TestExportVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	texts := trickyTexts()
	cases := make([]exportCase, 0, len(texts)+1)
	for i, text := range texts {
		entries := []Entry{trickyEntry(i, text)}
		file, err := EncodeMemoryFile(text, time.Date(2026, 1, 2, 3, 4, 5, i*1000, time.UTC), entries)
		if err != nil {
			t.Fatal(err)
		}
		read := decodeVector(text, string(file))
		read.File = ""
		cases = append(cases, exportCase{Workspace: text, Entries: entries, File: string(file), Decoded: read})
	}
	empty := Entry{ID: parityFirst, Kind: KindPinned, Label: "l", Summary: "s", Author: AuthorUser, Verified: true, Validity: ValidityValid, Revision: 1, UpdatedAt: time.UnixMilli(0).UTC()}
	file, err := EncodeMemoryFile("w", time.Unix(1_790_000_000, 0), []Entry{empty})
	if err != nil {
		t.Fatal(err)
	}
	read := decodeVector("empty", string(file))
	read.File = ""
	cases = append(cases, exportCase{Workspace: "w", Entries: []Entry{empty}, File: string(file), Decoded: read})
	checkRustVector(t, "export.json", cases)
}
