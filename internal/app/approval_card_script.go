package app

import (
	"strings"
	"unicode"
)

const (
	runeVS16 rune = 0xFE0F
	runeZWJ  rune = 0x200D
)

func runeInRanges(r rune, ranges [][2]rune) bool {
	for _, rg := range ranges {
		if r >= rg[0] && r <= rg[1] {
			return true
		}
	}
	return false
}

func isBMPEmoji(r rune) bool {
	if r >= 0x2600 && r <= 0x27BF {
		return true
	}
	if r >= 0x23E9 && r <= 0x23F3 {
		return true
	}
	if r >= 0x2194 && r <= 0x2199 {
		return true
	}
	return isBMPEmojiSparse(r)
}

func isBMPEmojiSparse(r rune) bool {
	switch r {
	case 0x00A9, 0x00AE, 0x203C, 0x2049, 0x2122, 0x2139, 0x21A9, 0x21AA,
		0x231A, 0x231B, 0x2328, 0x23CF, 0x23F8, 0x23F9, 0x23FA, 0x24C2,
		0x25AA, 0x25AB, 0x25B6, 0x25C0, 0x25FB, 0x25FC, 0x25FD, 0x25FE,
		0x2934, 0x2935, 0x2B05, 0x2B06, 0x2B07, 0x2B1B, 0x2B1C, 0x2B50,
		0x2B55, 0x3030, 0x303D, 0x3297, 0x3299:
		return true
	}
	return false
}

// isExtendedPictographic reports whether r is a Unicode Extended_Pictographic
// code point (emoji and pictographs allowed to pair with a single U+FE0F or
// U+200D joiner).
func isExtendedPictographic(r rune) bool {
	if r < 0x00A9 {
		return false
	}
	if r >= 0x1F000 && r <= 0x1FAFF {
		return true
	}
	if r > 0x3299 {
		return false
	}
	return isBMPEmoji(r)
}

// isAllowedEmojiJoiner reports whether a single U+FE0F (VS16) immediately
// follows an Extended_Pictographic rune, or a single U+200D (ZWJ) sits between
// two Extended_Pictographic runes (allowing an intervening single VS16 on the
// left side, such as U+2764 U+FE0F U+200D U+1F525).
func isAllowedEmojiJoiner(r, next rune, prevIsEmojiBase, prevIsEmojiOrVS16 bool) bool {
	if r == runeVS16 {
		return prevIsEmojiBase
	}
	if r == runeZWJ {
		return prevIsEmojiOrVS16 && isExtendedPictographic(next)
	}
	return false
}

// isCombiningOverlay reports whether r is a combining overlay/strikethrough/
// solidus mark commonly used to disguise command text.
func isCombiningOverlay(r rune) bool {
	return runeInRanges(r, [][2]rune{
		{0x0334, 0x0338}, // tilde, short/long stroke, short/long solidus overlays
		{0x0488, 0x0489}, // Cyrillic combining hundreds/millions signs
		{0x20D2, 0x20D3},
		{0x20D8, 0x20DB},
		{0x20E5, 0x20E6},
		{0x20EA, 0x20EB},
		{0xFE20, 0xFE2F}, // combining half marks
	})
}

// hasMixedScriptOrSpoofing reports whether s contains a mixed-script token
// (e.g. Cyrillic and Latin homoglyphs in one identifier), a combining overlay
// mark (e.g. U+0336 strikethrough), or a strong right-to-left letter that can
// reorder surrounding text.
func hasMixedScriptOrSpoofing(s string) bool {
	tokenScript := scriptNone
	for _, r := range s {
		var ok bool
		if r < 0x80 {
			ok = updateASCIIScript(r, &tokenScript)
		} else {
			ok = updateNonASCIIScript(r, &tokenScript)
		}
		if !ok {
			return true
		}
	}
	return false
}

func updateASCIIScript(r rune, tokenScript *scriptGroup) bool {
	if (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') {
		if *tokenScript != scriptNone && *tokenScript != scriptLatin {
			return false
		}
		*tokenScript = scriptLatin
		return true
	}
	if (r >= '0' && r <= '9') || r == '_' || r == '-' {
		return true
	}
	*tokenScript = scriptNone
	return true
}

func updateNonASCIIScript(r rune, tokenScript *scriptGroup) bool {
	if isRTL(r) || isCombiningOverlay(r) {
		return false
	}
	if !isTokenRune(r) {
		*tokenScript = scriptNone
		return true
	}
	sc := tokenLetterScript(r)
	if sc == scriptNone {
		return true
	}
	if *tokenScript != scriptNone && *tokenScript != sc {
		return false
	}
	*tokenScript = sc
	return true
}

func tokenLetterScript(r rune) scriptGroup {
	if !unicode.IsLetter(r) {
		return scriptNone
	}
	return runeScriptGroup(r)
}

func isTokenRune(r rune) bool {
	return unicode.IsLetter(r) || unicode.IsNumber(r) || r == '_' || r == '-'
}

type scriptGroup uint8

const (
	scriptNone scriptGroup = iota
	scriptLatin
	scriptCyrillic
	scriptGreek
	scriptArmenian
	scriptCherokee
	scriptGeorgian
	scriptHebrew
	scriptArabic
	scriptCJK
	scriptHangul
	scriptDevanagari
	scriptOther
)

func runeScriptGroup(r rune) scriptGroup {
	if unicode.Is(unicode.Common, r) || unicode.Is(unicode.Inherited, r) {
		return scriptNone
	}
	if unicode.In(r, unicode.Han, unicode.Hiragana, unicode.Katakana) {
		return scriptCJK
	}
	table := [...]struct {
		group scriptGroup
		rt    *unicode.RangeTable
	}{
		{scriptLatin, unicode.Latin},
		{scriptCyrillic, unicode.Cyrillic},
		{scriptGreek, unicode.Greek},
		{scriptArmenian, unicode.Armenian},
		{scriptCherokee, unicode.Cherokee},
		{scriptGeorgian, unicode.Georgian},
		{scriptHebrew, unicode.Hebrew},
		{scriptArabic, unicode.Arabic},
		{scriptHangul, unicode.Hangul},
		{scriptDevanagari, unicode.Devanagari},
	}
	for _, entry := range table {
		if unicode.Is(entry.rt, r) {
			return entry.group
		}
	}
	return scriptOther
}

// cardMixedScript checks every untrusted text field on the request and card for
// mixed-script tokens, combining overlays, or strong RTL letters.
func cardMixedScript(v *PendingInteractionView, c *ApprovalCard) bool {
	if c.HasRTLCharacters {
		return true
	}
	if hasMixedScriptOrSpoofing(v.Tool) || hasMixedScriptOrSpoofing(v.Summary) || hasMixedScriptOrSpoofing(v.Body) {
		return true
	}
	if strings.TrimSpace(v.Detail) != "" {
		if hasMixedScriptOrSpoofing(v.Detail) {
			return true
		}
		if d := pickDisplayInput(v.Detail); d.Found && hasMixedScriptOrSpoofing(d.Value) {
			return true
		}
	}
	return optionsOrQuestionsMixedScript(v)
}

func optionsOrQuestionsMixedScript(v *PendingInteractionView) bool {
	for _, opt := range v.Options {
		if hasMixedScriptOrSpoofing(opt.Label) || hasMixedScriptOrSpoofing(opt.Description) {
			return true
		}
	}
	for i := range v.Questions {
		q := &v.Questions[i]
		if hasMixedScriptOrSpoofing(q.Header) || hasMixedScriptOrSpoofing(q.Prompt) {
			return true
		}
		for _, opt := range q.Options {
			if hasMixedScriptOrSpoofing(opt.Label) || hasMixedScriptOrSpoofing(opt.Description) {
				return true
			}
		}
	}
	return false
}
