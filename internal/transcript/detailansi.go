package transcript

import (
	"strconv"
	"strings"
	"unicode/utf8"
)

// Terminal output (FUG-547): the escape sequences of a command's output become plain text plus the styled
// spans the host found, so a client colours without parsing ANSI. Only the Select Graphic Rendition subset
// that carries meaning is kept (the eight foreground hues, bold, dim and reset); every other sequence is
// consumed and dropped, never shown as text. The parser is total: any string in, plain text out.

const (
	escByte = 0x1b
	belByte = 0x07
	// maxTerminalSpans bounds the spans of one body; a longer output keeps its text and its first spans.
	maxTerminalSpans = 20000
)

// TerminalSpan styles Text[Start:End] of a terminal body. FG is 0 for the default colour, else 1 to 8:
// black, red, green, yellow, blue, magenta, cyan, white.
type TerminalSpan struct {
	Start, End int
	FG         int
	Bold, Dim  bool
}

type ansiStyle struct {
	fg        int
	bold, dim bool
}

func (s ansiStyle) plain() bool { return s.fg == 0 && !s.bold && !s.dim }

// StripANSI is the text with every escape sequence removed and the spans that style it.
func StripANSI(input string) (string, []TerminalSpan) {
	if strings.IndexByte(input, escByte) < 0 {
		return strings.ReplaceAll(input, "\r", ""), nil
	}
	var out strings.Builder
	out.Grow(len(input))
	var spans []TerminalSpan
	var style ansiStyle
	spanStart := 0
	// close ends the span that began at spanStart, when the style is not plain and any text was written.
	closeSpan := func() {
		if !style.plain() && out.Len() > spanStart && len(spans) < maxTerminalSpans {
			spans = append(spans, TerminalSpan{Start: spanStart, End: out.Len(), FG: style.fg, Bold: style.bold, Dim: style.dim})
		}
		spanStart = out.Len()
	}
	for i := 0; i < len(input); {
		c := input[i]
		switch {
		case c == '\n':
			// A span never crosses a line, so a client styles line by line.
			closeSpan()
			out.WriteByte(c)
			spanStart = out.Len()
			i++
		case c == '\r':
			i++
		case c != escByte:
			out.WriteByte(c)
			i++
		default:
			var params string
			var final byte
			i, params, final = skipEscape(input, i)
			if final == 'm' {
				closeSpan()
				style = applySGR(style, params)
			}
		}
	}
	closeSpan()
	return out.String(), spans
}

// skipEscape reads the escape sequence at input[i] and returns the index after it. For a CSI sequence it
// also returns the parameters and the final byte; for any other it returns no final byte.
func skipEscape(input string, i int) (next int, params string, final byte) {
	if i+1 >= len(input) {
		return i + 1, "", 0
	}
	switch input[i+1] {
	case '[':
		return skipCSI(input, i)
	case ']':
		return skipOSC(input, i), "", 0
	case '\n':
		return i + 1, "", 0
	}
	// A two-byte escape (ESC c, ESC 7): the second is a whole character, so a multi-byte one is never split.
	_, width := utf8.DecodeRuneInString(input[i+1:])
	return i + 1 + width, "", 0
}

// skipCSI reads "ESC [ parameters intermediates final". A sequence cut short by a newline or the end is dropped.
func skipCSI(input string, i int) (next int, params string, final byte) {
	j := i + 2
	for j < len(input) && input[j] >= '0' && input[j] <= '?' {
		j++
	}
	params = input[i+2 : j]
	for j < len(input) && input[j] >= ' ' && input[j] <= '/' {
		j++
	}
	if j < len(input) && input[j] >= '@' && input[j] <= '~' {
		return j + 1, params, input[j]
	}
	return j, "", 0
}

// skipOSC reads a window title or a hyperlink: it ends at BEL or ESC \; unterminated, it ends at the line.
func skipOSC(input string, i int) int {
	j := i + 2
	for j < len(input) && input[j] != belByte && input[j] != '\n' && !isStringTerminator(input, j) {
		j++
	}
	switch {
	case j < len(input) && input[j] == escByte:
		return j + 2
	case j < len(input) && input[j] == belByte:
		return j + 1
	}
	return j
}

func isStringTerminator(input string, at int) bool {
	return input[at] == escByte && at+1 < len(input) && input[at+1] == '\\'
}

// applySGR applies one SGR parameter list. Unknown codes leave the style alone and extended colours are
// skipped whole.
func applySGR(style ansiStyle, params string) ansiStyle {
	codes := []string{"0"}
	if params != "" {
		codes = strings.Split(params, ";")
	}
	for i := 0; i < len(codes); i++ {
		code, ok := sgrCode(codes[i])
		if !ok {
			continue
		}
		if code == 38 || code == 48 || code == 58 {
			// 38;5;n takes one more parameter and 38;2;r;g;b three: skip them so they are not read as codes.
			i += extendedColorSkip(codes, i)
			continue
		}
		style = applySGRCode(style, code)
	}
	return style
}

// sgrCode reads one parameter; an empty one is 0 and a sub-parameter form (38:2::r:g:b) or a word is not a code.
func sgrCode(raw string) (int, bool) {
	if raw == "" {
		return 0, true
	}
	if strings.Contains(raw, ":") {
		return 0, false
	}
	code, err := strconv.Atoi(raw)
	return code, err == nil
}

func applySGRCode(style ansiStyle, code int) ansiStyle {
	switch {
	case code == 0:
		return ansiStyle{}
	case code == 1:
		style.bold = true
	case code == 2:
		style.dim = true
	case code == 22:
		style.bold, style.dim = false, false
	case code >= 30 && code <= 37:
		style.fg = code - 30 + 1
	case code >= 90 && code <= 97:
		style.fg = code - 90 + 1
	case code == 39:
		style.fg = 0
	}
	return style
}

func extendedColorSkip(codes []string, i int) int {
	if i+1 >= len(codes) {
		return 1
	}
	switch codes[i+1] {
	case "5":
		return 2
	case "2":
		return 4
	}
	return 1
}
