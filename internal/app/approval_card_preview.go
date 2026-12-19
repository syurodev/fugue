package app

import (
	"encoding/json"
	"fmt"
	"strings"
	"unicode"
	"unicode/utf8"
)

// The preview keys are matched exactly, the same as the host's header summary.
const (
	previewKeyCommand  = "command"
	previewKeyFilePath = "file_path"
)

// cardPreview is what a card shows for the detail (or else the body) of a
// request: the command or file path of a JSON tool input plus how many other
// fields it hides, with the whole input behind "Show full".
func cardPreview(detail, body string) CardPreview {
	fields := parseObject(detail)
	var p CardPreview
	var hiddenA, hiddenB, truncA, truncB bool
	for _, key := range [...]string{previewKeyCommand, previewKeyFilePath} {
		raw, ok := fields[key]
		if !ok {
			continue
		}
		s, isString := raw.(string)
		if !isString || strings.TrimSpace(s) == "" {
			continue
		}
		p.Text, hiddenA, truncA = escapeInvisible(s, CardPreviewMaxBytes)
		p.FullInput, hiddenB, truncB = escapeInvisible(detail, CardFullInputMaxBytes)
		p.HiddenFieldCount = len(fields) - 1
		p.Language = CardLangText
		if key == previewKeyCommand {
			p.Language = CardLangShell
		}
		p.HasHiddenCharacters = hiddenA || hiddenB
		p.Truncated = truncA || truncB
		return p
	}
	shown := detail
	if shown == "" {
		shown = body
	}
	p.Text, p.HasHiddenCharacters, p.Truncated = escapeInvisible(shown, CardPreviewMaxBytes)
	p.Language = CardLangText
	if detail != "" && fields != nil {
		p.Language = CardLangJSON
	}
	return p
}

func parseObject(detail string) map[string]any {
	if detail == "" {
		return nil
	}
	var m map[string]any
	if err := json.Unmarshal([]byte(detail), &m); err != nil {
		return nil
	}
	return m
}

// invisibleOther lists invisible characters outside Cc, Cf, Zl and Zp:
// combining grapheme joiner, Hangul fillers and the halfwidth filler.
func invisibleOther(r rune) bool {
	switch r {
	case 0x034F, 0x115F, 0x1160, 0x3164, 0xFFA0:
		return true
	}
	return false
}

// needsEscape reports whether r could make text look different from what it
// is: C0 and C1 controls except newline and tab, every Cf format character
// (bidi controls, zero-width characters), line and paragraph separators.
func needsEscape(r rune) bool {
	if r == '\n' || r == '\t' {
		return false
	}
	return unicode.IsControl(r) || unicode.Is(unicode.Cf, r) || r == 0x2028 || r == 0x2029 || invisibleOther(r)
}

// escapeInvisible replaces invisible characters and invalid UTF-8 bytes with
// visible \u{HEX} (\x{HH} for a bad byte). It escapes for display and never
// strips. The output is cut at maxBytes on a character boundary (never inside
// an escape); truncated reports the cut. hidden reports that anything was
// escaped.
func escapeInvisible(s string, maxBytes int) (out string, hidden, truncated bool) {
	var b strings.Builder
	b.Grow(min(len(s), maxBytes))
	for i := 0; i < len(s); {
		r, size := utf8.DecodeRuneInString(s[i:])
		var piece string
		switch {
		case r == utf8.RuneError && size == 1:
			piece = fmt.Sprintf(`\x{%02X}`, s[i])
			hidden = true
		case needsEscape(r):
			piece = fmt.Sprintf(`\u{%X}`, r)
			hidden = true
		default:
			piece = s[i : i+size]
		}
		if b.Len()+len(piece) > maxBytes {
			return b.String(), hidden, true
		}
		b.WriteString(piece)
		i += size
	}
	return b.String(), hidden, false
}
