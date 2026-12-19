package app

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strings"
	"unicode"
	"unicode/utf8"
)

// cardPreview is what a card shows for the detail (or else the body) of a
// request: the command or file path of a JSON tool input plus how many other
// fields it hides, with the whole input behind "Show full".
func cardPreview(detail, body string) CardPreview {
	d := pickDisplayInput(detail)
	if d.Found {
		var p CardPreview
		var textHidden bool
		p.Text, textHidden, p.TextTruncated = escapeInvisible(d.Value, CardPreviewMaxBytes)
		p.HiddenFieldCount = d.Fields - 1
		p.Language = CardLangText
		if d.Key == displayKeyCommand {
			p.Language = CardLangShell
		}
		if !jsonFullInput(&p, detail) {
			fullInput(&p, detail, true)
		}
		p.HasHiddenCharacters = p.HasHiddenCharacters || textHidden
		return p
	}
	shown, fromDetail := detail, true
	if shown == "" {
		shown, fromDetail = body, false
	}
	var p CardPreview
	p.Text, p.HasHiddenCharacters, p.TextTruncated = escapeInvisible(shown, CardPreviewMaxBytes)
	p.Language = CardLangText
	if d.Object {
		p.Language = CardLangJSON
	}
	textHidden := p.HasHiddenCharacters
	switch {
	case fromDetail && jsonFullInput(&p, shown):
	case p.TextTruncated:
		fullInput(&p, shown, fromDetail)
	}
	p.HasHiddenCharacters = p.HasHiddenCharacters || textHidden
	return p
}

// fullInput fills the full-input fields of p from src, escaped and capped.
// When src is the request's detail and comes out unchanged, FullInput stays
// empty and FullInputIsDetail says so: the client shows detail then.
func fullInput(p *CardPreview, src string, isDetail bool) {
	out, hidden, trunc := escapeInvisible(src, CardFullInputMaxBytes)
	p.HasHiddenCharacters, p.FullInputTruncated = hidden, trunc
	if isDetail && !hidden && !trunc {
		p.FullInputIsDetail = true
		return
	}
	p.FullInput = out
}

// needsEscape reports whether r could make text look different from what it
// is. Everything but letters, marks, numbers, punctuation and symbols is
// escaped: C0 and C1 controls (except newline and tab), format characters
// (bidi controls, zero-width characters), separators and non-ASCII spaces,
// private use, surrogates and unassigned code points. On top of those, the
// letters, marks and symbols that are invisible: variation selectors, every
// other default-ignorable code point (Hangul fillers, combining grapheme
// joiner, tag characters and others) and U+2800 BRAILLE PATTERN BLANK.
func needsEscape(r rune) bool {
	switch {
	case r == '\n' || r == '\t' || (r >= ' ' && r < 0x7F):
		return false
	case r == 0x2800:
		return true
	}
	return unicode.Is(unicode.Variation_Selector, r) ||
		unicode.Is(unicode.Other_Default_Ignorable_Code_Point, r) ||
		!unicode.In(r, unicode.L, unicode.M, unicode.N, unicode.P, unicode.S)
}

// escapeInvisible replaces invisible characters and invalid UTF-8 bytes with
// visible \u{HEX} (\x{HH} for a bad byte). It escapes for display and never
// strips. The output is cut at maxBytes on a character boundary (never inside
// an escape) and truncated reports the cut; the whole input is still scanned,
// so hidden reports escapes anywhere, also past the cut.
func escapeInvisible(s string, maxBytes int) (out string, hidden, truncated bool) {
	var b strings.Builder
	b.Grow(min(len(s), maxBytes))
	for i := 0; i < len(s); {
		r, size := utf8.DecodeRuneInString(s[i:])
		piece := s[i : i+size]
		switch {
		case r == utf8.RuneError && size == 1:
			piece, hidden = fmt.Sprintf(`\x{%02X}`, s[i]), true
		case needsEscape(r):
			piece, hidden = fmt.Sprintf(`\u{%X}`, r), true
		}
		switch {
		case truncated:
			if hidden {
				return b.String(), hidden, truncated
			}
		case b.Len()+len(piece) > maxBytes:
			truncated = true
		default:
			b.WriteString(piece)
		}
		i += size
	}
	return b.String(), hidden, truncated
}

// jsonFullInput walks a JSON detail: every decoded string and key goes through
// needsEscape, so a control character written as a JSON escape (\u001b) is
// found too. When something is found, FullInput is the JSON re-emitted with
// each such character as a visible \u{HEX}, capped, and the card is flagged;
// it reports whether that happened. Clients render detail and full_input as
// literal text and never JSON-decode them for display.
func jsonFullInput(p *CardPreview, detail string) bool {
	rendered, found := renderJSON(detail)
	if !found {
		return false
	}
	p.HasHiddenCharacters = true
	p.FullInputIsDetail = false
	p.FullInput, _, p.FullInputTruncated = escapeInvisible(rendered, CardFullInputMaxBytes)
	return true
}

type jsonFrame struct {
	object bool
	n      int
}

// jsonRenderer re-emits tokens, tracking the separators itself.
type jsonRenderer struct {
	b     strings.Builder
	stack []jsonFrame
	found bool
}

// renderJSON re-emits valid JSON token by token with invisible characters of
// strings and keys as \u{HEX}; found reports that there were any. Invalid JSON
// gives found=false (the raw scan covers it).
func renderJSON(src string) (out string, found bool) {
	dec := json.NewDecoder(strings.NewReader(src))
	dec.UseNumber()
	var r jsonRenderer
	for {
		tok, err := dec.Token()
		if err != nil {
			return r.b.String(), r.found && errors.Is(err, io.EOF) && len(r.stack) == 0
		}
		r.token(tok)
	}
}

func (r *jsonRenderer) token(tok json.Token) {
	delim, isDelim := tok.(json.Delim)
	if isDelim && (delim == '}' || delim == ']') {
		r.b.WriteRune(rune(delim))
		r.stack = r.stack[:len(r.stack)-1]
		r.bump()
		return
	}
	r.separator()
	if isDelim {
		r.b.WriteRune(rune(delim))
		r.stack = append(r.stack, jsonFrame{object: delim == '{'})
		return
	}
	switch v := tok.(type) {
	case string:
		text, hidden := displayJSONString(v)
		r.found = r.found || hidden
		r.b.WriteString(text)
	case json.Number:
		r.b.WriteString(v.String())
	case nil:
		r.b.WriteString("null")
	default:
		fmt.Fprint(&r.b, v) // bool
	}
	r.bump()
}

// separator writes the comma or colon that precedes the next token.
func (r *jsonRenderer) separator() {
	n := len(r.stack)
	if n == 0 {
		return
	}
	switch f := r.stack[n-1]; {
	case f.object && f.n%2 == 1:
		r.b.WriteByte(':')
	case f.n > 0:
		r.b.WriteByte(',')
	}
}

func (r *jsonRenderer) bump() {
	if n := len(r.stack); n > 0 {
		r.stack[n-1].n++
	}
}

// displayJSONString quotes s as JSON text with each invisible character as a
// visible \u{HEX}.
func displayJSONString(s string) (string, bool) {
	var b strings.Builder
	hidden := false
	b.WriteByte('"')
	for _, r := range s {
		switch {
		case r == '"' || r == '\\':
			b.WriteByte('\\')
			b.WriteRune(r)
		case r == '\n':
			b.WriteString(`\n`)
		case r == '\t':
			b.WriteString(`\t`)
		case needsEscape(r):
			fmt.Fprintf(&b, `\u{%X}`, r)
			hidden = true
		default:
			b.WriteRune(r)
		}
	}
	b.WriteByte('"')
	return b.String(), hidden
}
