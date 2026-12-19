package app

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strings"
	"unicode"
	"unicode/utf8"

	"golang.org/x/text/unicode/bidi"
)

// cardPreview is what a card shows for the detail (or else the body) of a
// request: the command or file path of a JSON tool input plus how many other
// fields it hides, with the whole input behind "Show full".
func cardPreview(detail, body string) CardPreview {
	d := pickDisplayInput(detail)
	if d.Found {
		var p CardPreview
		var textHidden, textRTL bool
		p.Text, textHidden, textRTL, p.TextTruncated = escapeText(d.Value, CardPreviewMaxBytes, true)
		p.HiddenFieldCount = d.Fields - 1
		p.Language = CardLangText
		if d.Key == displayKeyCommand {
			p.Language = CardLangShell
		}
		if !jsonFullInput(&p, detail) {
			fullInput(&p, detail, true)
		}
		p.addFlags(textHidden, textRTL)
		return p
	}
	shown, fromDetail := detail, true
	if shown == "" {
		shown, fromDetail = body, false
	}
	var p CardPreview
	p.Text, p.HasHiddenCharacters, p.HasRTLCharacters, p.TextTruncated = escapeText(shown, CardPreviewMaxBytes, true)
	p.Language = CardLangText
	if d.Object {
		p.Language = CardLangJSON
	}
	textHidden, textRTL := p.HasHiddenCharacters, p.HasRTLCharacters
	switch {
	case fromDetail && jsonFullInput(&p, shown):
	case p.TextTruncated:
		fullInput(&p, shown, fromDetail)
	}
	p.addFlags(textHidden, textRTL)
	return p
}

// addFlags ORs the flags of the text into those the full input set.
func (p *CardPreview) addFlags(hidden, rtl bool) {
	p.HasHiddenCharacters = p.HasHiddenCharacters || hidden
	p.HasRTLCharacters = p.HasRTLCharacters || rtl
}

// fullInput fills the full-input fields of p from src, escaped and capped.
// When src is the request's detail and comes out unchanged, FullInput stays
// empty and FullInputIsDetail says so: the client shows detail then.
func fullInput(p *CardPreview, src string, isDetail bool) {
	out, hidden, rtl, trunc := escapeText(src, CardFullInputMaxBytes, true)
	p.HasHiddenCharacters, p.HasRTLCharacters, p.FullInputTruncated = hidden, rtl, trunc
	if isDetail && !hidden && !rtl && !trunc {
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

// isRTL reports whether r is a strong right-to-left character (bidi class R
// or AL: Hebrew, Arabic, Syriac, Thaana, N'Ko, Samaritan and the like).
// GPUI on Linux (cosmic-text) does not honour a left-to-right override, so
// the host escapes these in the input a command is read from: a command stays
// in logical order on every client.
func isRTL(r rune) bool {
	if r < 0x590 {
		return false
	}
	c := bidiProps(r)
	return c == bidi.R || c == bidi.AL
}

func bidiProps(r rune) bidi.Class {
	p, _ := bidi.LookupRune(r)
	return p.Class()
}

// escapeInvisible replaces invisible characters and invalid UTF-8 bytes with
// visible \u{HEX} (\x{HH} for a bad byte). It escapes for display and never
// strips. The output is cut at maxBytes on a character boundary (never inside
// an escape) and truncated reports the cut; the whole input is still scanned,
// so hidden reports escapes anywhere, also past the cut.
func escapeInvisible(s string, maxBytes int) (out string, hidden, truncated bool) {
	out, hidden, _, truncated = escapeText(s, maxBytes, false)
	return out, hidden, truncated
}

// escapeRune is the display form of one character (piece is its bytes).
func escapeRune(piece string, r rune, rtl bool) (out string, hidden, rtlSeen bool) {
	switch {
	case r == utf8.RuneError && len(piece) == 1:
		return fmt.Sprintf(`\x{%02X}`, piece[0]), true, false
	case needsEscape(r):
		return fmt.Sprintf(`\u{%X}`, r), true, false
	case rtl && isRTL(r):
		return fmt.Sprintf(`\u{%X}`, r), false, true
	}
	return piece, false, false
}

// escapeText is escapeInvisible that, with rtl set, also escapes strong
// right-to-left characters; rtlSeen reports that any was escaped, also past
// the cut. Those escapes do not set hidden: they have their own flag.
func escapeText(s string, maxBytes int, rtl bool) (out string, hidden, rtlSeen, truncated bool) {
	var b strings.Builder
	b.Grow(min(len(s), maxBytes))
	var state emojiJoinState
	for i := 0; i < len(s); {
		r, size := utf8.DecodeRuneInString(s[i:])
		piece, h, rs := escapeWithEmoji(s, i, size, r, rtl, &state)
		hidden, rtlSeen = hidden || h, rtlSeen || rs
		switch {
		case truncated:
			if hidden && (rtlSeen || !rtl) {
				return b.String(), hidden, rtlSeen, truncated
			}
		case b.Len()+len(piece) > maxBytes:
			truncated = true
		default:
			b.WriteString(piece)
		}
		i += size
	}
	return b.String(), hidden, rtlSeen, truncated
}

type emojiJoinState struct {
	prevBase     bool
	prevBaseOrVS bool
}

func escapeWithEmoji(s string, i, size int, r rune, rtl bool, st *emojiJoinState) (piece string, hidden, rtlSeen bool) {
	next := utf8.RuneError
	if i+size < len(s) {
		next, _ = utf8.DecodeRuneInString(s[i+size:])
	}
	if isAllowedEmojiJoiner(r, next, st.prevBase, st.prevBaseOrVS) {
		st.prevBase, st.prevBaseOrVS = false, r == runeVS16
		return s[i : i+size], false, false
	}
	piece, hidden, rtlSeen = escapeRune(s[i:i+size], r, rtl)
	isEmoji := isExtendedPictographic(r) && !hidden && !rtlSeen
	st.prevBase, st.prevBaseOrVS = isEmoji, isEmoji
	return piece, hidden, rtlSeen
}

// jsonFullInput walks a JSON detail: every decoded string and key goes through
// needsEscape, so a control character written as a JSON escape (\u001b) is
// found too. When something is found, FullInput is the JSON re-emitted with
// each such character as a visible \u{HEX}, capped, and the card is flagged;
// it reports whether that happened. Clients render detail and full_input as
// literal text and never JSON-decode them for display.
func jsonFullInput(p *CardPreview, detail string) bool {
	rendered, hidden, rtl, found := renderJSON(detail)
	if !found {
		return false
	}
	p.HasHiddenCharacters = p.HasHiddenCharacters || hidden
	p.HasRTLCharacters = p.HasRTLCharacters || rtl
	p.FullInputIsDetail = false
	p.FullInput, _, _, p.FullInputTruncated = escapeText(rendered, CardFullInputMaxBytes, true)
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
	hid   bool
	rtl   bool
}

// renderJSON re-emits valid JSON token by token with invisible characters of
// strings and keys as \u{HEX}; found reports that there were any. Invalid JSON
// gives found=false (the raw scan covers it).
func renderJSON(src string) (out string, hidden, rtl, found bool) {
	dec := json.NewDecoder(strings.NewReader(src))
	dec.UseNumber()
	var r jsonRenderer
	for {
		tok, err := dec.Token()
		if err != nil {
			return r.b.String(), r.hid, r.rtl, r.found && errors.Is(err, io.EOF) && len(r.stack) == 0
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
		r.str(v)
	case json.Number:
		r.b.WriteString(v.String())
	case nil:
		r.b.WriteString("null")
	default:
		fmt.Fprint(&r.b, v) // bool
	}
	r.bump()
}

func (r *jsonRenderer) str(v string) {
	text, hidden, rtl := displayJSONString(v)
	r.hid, r.rtl = r.hid || hidden, r.rtl || rtl
	r.found = r.found || hidden || rtl
	r.b.WriteString(text)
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
// visible \u{HEX}, and strong right-to-left characters the same.
func displayJSONString(s string) (string, bool, bool) {
	var b strings.Builder
	hidden, rtl := false, false
	prevEmojiBase, prevEmojiOrVS16 := false, false
	b.WriteByte('"')
	for i := 0; i < len(s); {
		r, size := utf8.DecodeRuneInString(s[i:])
		next := utf8.RuneError
		if i+size < len(s) {
			next, _ = utf8.DecodeRuneInString(s[i+size:])
		}
		i += size
		if isAllowedEmojiJoiner(r, next, prevEmojiBase, prevEmojiOrVS16) {
			b.WriteRune(r)
			prevEmojiBase, prevEmojiOrVS16 = false, r == runeVS16
			continue
		}
		prevEmojiBase, prevEmojiOrVS16 = false, false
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
		case isRTL(r):
			fmt.Fprintf(&b, `\u{%X}`, r)
			rtl = true
		default:
			b.WriteRune(r)
			isEmoji := isExtendedPictographic(r)
			prevEmojiBase, prevEmojiOrVS16 = isEmoji, isEmoji
		}
	}
	b.WriteByte('"')
	return b.String(), hidden, rtl
}
