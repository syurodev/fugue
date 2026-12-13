package classify

import (
	"regexp"
	"strconv"
	"strings"
)

// Placeholders of Redact.
const (
	redactedLiteral   = "'«redacted»'"
	redactedStatement = "-- statement withheld: it may hold a password"
)

var (
	passwordAssign = regexp.MustCompile(`(?i)password\s*=\s*\S+`)
	urlCredentials = regexp.MustCompile(`(?i)://[^/\s:@]*:[^@\s]+@`)
)

// passwordWords are the words after which a string literal is a credential.
func isPasswordWord(w string) bool {
	switch w {
	case "PASSWORD", "OLD_PASSWORD", "MASTER_PASSWORD", "SOURCE_PASSWORD", "SSLPASSWORD", "PASSFILE":
		return true
	}
	return false
}

// Redact replaces the secrets in the statements of sql, for the query history
// (database.mdx DB-16). A string literal becomes '«redacted»' when it follows a
// password keyword (PASSWORD, ENCRYPTED PASSWORD, IDENTIFIED BY, IDENTIFIED WITH
// <plugin> BY or AS, SET PASSWORD ... =, PASSWORD(...), OLD_PASSWORD(...),
// REPLACE in ALTER USER, MASTER_PASSWORD and SOURCE_PASSWORD, OPTIONS entries
// named password, sslpassword or passfile), when it holds password=..., or when
// isSecret says its content looks like one (the secret scanner). A statement the
// tokenizer cannot prove (unterminated or an executable comment) that mentions
// PASSWORD or IDENTIFIED is replaced whole. It reports whether anything changed.
func Redact(sql string, d Dialect, isSecret func(string) bool) (string, bool) {
	var b strings.Builder
	last, changed := 0, false
	replace := func(from, to int, with string) {
		b.WriteString(sql[last:from])
		b.WriteString(with)
		last, changed = to, true
	}
	for _, raw := range scan(sql, d) {
		if raw.bad || raw.exec {
			text := strings.ToUpper(sql[raw.start:raw.end])
			if strings.Contains(text, "PASSWORD") || strings.Contains(text, "IDENTIFIED") {
				replace(raw.start, raw.end, redactedStatement)
			}
			continue
		}
		for _, sp := range secretSpans(sql, raw.toks, isSecret) {
			replace(sp[0], sp[1], redactedLiteral)
		}
	}
	if !changed {
		return sql, false
	}
	b.WriteString(sql[last:])
	return b.String(), true
}

// secretSpans lists the literals of a statement to hide, in order. A literal
// prefix (E, N, B, X, U&, _charset) is part of its span.
func secretSpans(sql string, toks []token, isSecret func(string) bool) [][2]int {
	hide := map[int]bool{}
	for i := range toks {
		t := &toks[i]
		switch {
		case t.kind == tokString && literalLooksSecret(sql, t, isSecret):
			hide[i] = true
		case t.kind == tokWord:
			markAfterKeyword(toks, i, t.text, sql, hide)
		case t.kind == tokOther:
			// A quoted identifier is compared after unquoting: "password" 'x'.
			if name, ok := quotedName(toks, i, sql); ok {
				markAfterKeyword(toks, i, name, sql, hide)
			}
		}
	}
	var spans [][2]int
	for i, t := range toks {
		if hide[i] {
			spans = append(spans, [2]int{literalStart(toks, i, sql), t.to})
		}
	}
	return spans
}

// unquoteIdent returns the upper-cased name inside "..." or `...`, undoubling
// the quote character.
func unquoteIdent(text string) (string, bool) {
	if len(text) < 2 || (text[0] != '"' && text[0] != '`') || text[len(text)-1] != text[0] {
		return "", false
	}
	q := string(text[0])
	return strings.ToUpper(strings.ReplaceAll(text[1:len(text)-1], q+q, q)), true
}

// quotedName is the upper-cased name of the quoted identifier at toks[i]. A
// PostgreSQL U&"..." identifier also has its \XXXX and \+XXXXXX escapes decoded.
func quotedName(toks []token, i int, sql string) (string, bool) {
	text := sql[toks[i].from:toks[i].to]
	if i > 1 && toks[i-1].to == toks[i].from && sql[toks[i-1].from:toks[i-1].to] == "&" &&
		toks[i-2].kind == tokWord && toks[i-2].text == "U" && toks[i-2].to == toks[i-1].from && len(text) >= 2 && text[0] == '"' {
		text = unescapeUnicode(text, uescapeChar(toks, i+1, sql))
	}
	return unquoteIdent(text)
}

// uescapeChar is the escape character a U&"..." identifier declares with
// UESCAPE 'c' at toks[j], or a backslash.
func uescapeChar(toks []token, j int, sql string) byte {
	if j+1 < len(toks) && toks[j].kind == tokWord && toks[j].text == "UESCAPE" && toks[j+1].kind == tokString {
		if lit := literalContent(sql, &toks[j+1]); len(lit) == 1 {
			return lit[0]
		}
	}
	return '\\'
}

// skipUescape returns the index after a UESCAPE 'c' clause at toks[j], or j.
func skipUescape(toks []token, j int) int {
	if j+1 < len(toks) && toks[j].kind == tokWord && toks[j].text == "UESCAPE" && toks[j+1].kind == tokString {
		return j + 2
	}
	return j
}

// unescapeUnicode decodes the escapes of a U&"..." identifier: esc twice is the
// character itself, esc then XXXX or +XXXXXX is a code point. A malformed escape
// is left as it is.
func unescapeUnicode(text string, esc byte) string {
	var b strings.Builder
	for i := 0; i < len(text); i++ {
		if text[i] != esc {
			b.WriteByte(text[i])
			continue
		}
		digits := 4
		start := i + 1
		if start < len(text) && text[start] == '+' {
			digits, start = 6, start+1
		}
		if start < len(text) && text[start] == esc {
			b.WriteByte(esc)
			i = start
			continue
		}
		if start+digits > len(text) {
			b.WriteByte(esc)
			continue
		}
		prefix := `\u`
		if digits == 6 {
			prefix = `\U00`
		}
		// Unquote checks the code point, so no conversion of a number is needed.
		if r, err := strconv.Unquote(`"` + prefix + text[start:start+digits] + `"`); err == nil {
			b.WriteString(r)
			i = start + digits - 1
			continue
		}
		b.WriteByte(esc)
	}
	return b.String()
}

// literalStart is where the span of the string at toks[i] begins: a prefix glued
// to the quote belongs to the literal.
func literalStart(toks []token, i int, sql string) int {
	start := toks[i].from
	if i == 0 || toks[i-1].to != start {
		return start
	}
	prev := &toks[i-1]
	switch {
	case prev.kind == tokWord && isLiteralPrefix(prev.text):
		return prev.from
	case prev.kind == tokOther && sql[prev.from:prev.to] == "&" && i > 1 &&
		toks[i-2].kind == tokWord && toks[i-2].text == "U" && toks[i-2].to == prev.from:
		return toks[i-2].from
	}
	return start
}

func isLiteralPrefix(w string) bool {
	return w == "E" || w == "N" || w == "B" || w == "X" || strings.HasPrefix(w, "_")
}

// literalContent is the text inside the quotes of a string token.
func literalContent(sql string, t *token) string {
	text := sql[t.from:t.to]
	if text != "" && text[0] == '$' {
		tagEnd := strings.IndexByte(text[1:], '$') + 2
		if tagEnd >= 2 && len(text) >= 2*tagEnd {
			return text[tagEnd : len(text)-tagEnd]
		}
		return text
	}
	if len(text) >= 2 {
		return text[1 : len(text)-1]
	}
	return text
}

func literalLooksSecret(sql string, t *token, isSecret func(string) bool) bool {
	content := literalContent(sql, t)
	return passwordAssign.MatchString(content) || urlCredentials.MatchString(content) || (isSecret != nil && isSecret(content))
}

// markAfterKeyword hides the literals that the credential keyword w, at
// toks[i], names.
func markAfterKeyword(toks []token, i int, w, sql string, hide map[int]bool) {
	switch {
	case isPasswordWord(w):
		markPassword(toks, i, sql, hide)
	case w == "IDENTIFIED":
		markIdentified(toks, i, sql, hide)
	case w == "REPLACE" && len(toks) > 0 && toks[0].kind == tokWord && toks[0].text == kwAlter:
		markString(toks, i+1, sql, hide)
	}
}

// markIdentified handles IDENTIFIED BY 'x', IDENTIFIED WITH plugin BY or AS 'x',
// and MariaDB's IDENTIFIED VIA plugin USING 'x'. MariaDB lists plugins with OR
// (VIA a USING 'h1' OR b USING 'h2'), so every BY, AS and USING up to the next
// comma is followed, OR included.
func markIdentified(toks []token, i int, sql string, hide map[int]bool) {
	for j := i + 1; j < len(toks); j++ {
		t := &toks[j]
		if t.kind == tokOther && sql[t.from:t.to] == "," {
			return
		}
		if t.kind == tokWord && (t.text == "BY" || t.text == "AS" || t.text == "USING") {
			markString(toks, j+1, sql, hide)
		}
	}
}

// markPassword handles PASSWORD 'x', PASSWORD = 'x', PASSWORD FOR user = 'x' and
// PASSWORD('x').
func markPassword(toks []token, i int, sql string, hide map[int]bool) {
	j := skipUescape(toks, i+1)
	if j < len(toks) && toks[j].kind == tokOpen {
		markCall(toks, j, sql, hide)
		return
	}
	if j < len(toks) && toks[j].kind == tokWord && toks[j].text == "FOR" {
		for j < len(toks) && j <= i+12 && !isEquals(toks[j], sql) {
			j++
		}
	}
	if j < len(toks) && isEquals(toks[j], sql) {
		j++
	}
	markString(toks, j, sql, hide)
}

// markCall hides every string between the parentheses that open at toks[j].
func markCall(toks []token, j int, sql string, hide map[int]bool) {
	depth := toks[j].depth
	for ; j < len(toks); j++ {
		if toks[j].kind == tokClose && toks[j].depth <= depth {
			return
		}
		markString(toks, j, sql, hide)
	}
}

func isEquals(t token, sql string) bool { return t.kind == tokOther && sql[t.from:t.to] == "=" }

// markString hides the string at toks[j] (after its glued prefix) and every
// string right after it: adjacent literals concatenate ('hun' 'ter2'), and so do
// literals joined by || ('hun' || 'ter2').
func markString(toks []token, j int, sql string, hide map[int]bool) {
	for {
		k := stringAfterPrefix(toks, j, sql)
		if k < 0 {
			return
		}
		hide[k] = true
		j = k + 1
		if isConcat(toks, j, sql) {
			j += 2
		}
	}
}

// isConcat says toks[j] and toks[j+1] are the two bars of ||.
func isConcat(toks []token, j int, sql string) bool {
	return glued(toks, j, j+1) && toks[j].kind == tokOther && toks[j+1].kind == tokOther &&
		sql[toks[j].from:toks[j].to] == "|" && sql[toks[j+1].from:toks[j+1].to] == "|"
}

// isLiteralToken says the token is a string or a hex literal.
func isLiteralToken(t *token, sql string) bool { return t.kind == tokString || isHexLiteral(t, sql) }

// isHexLiteral says the token is a 0x... literal, which MySQL reads as a string.
func isHexLiteral(t *token, sql string) bool {
	text := sql[t.from:t.to]
	if t.kind != tokOther || len(text) < 3 || text[0] != '0' || (text[1] != 'x' && text[1] != 'X') {
		return false
	}
	for i := 2; i < len(text); i++ {
		if !strings.ContainsRune("0123456789abcdefABCDEF", rune(text[i])) {
			return false
		}
	}
	return true
}

// stringAfterPrefix returns the index of the string literal that starts at toks[j]
// or that follows a prefix glued to it (E, N, B, X, _charset, U&), or -1.
func stringAfterPrefix(toks []token, j int, sql string) int {
	if j >= len(toks) {
		return -1
	}
	if isLiteralToken(&toks[j], sql) {
		return j
	}
	if toks[j].kind != tokWord {
		return -1
	}
	if isLiteralPrefix(toks[j].text) && glued(toks, j, j+1) && toks[j+1].kind == tokString {
		return j + 1
	}
	if toks[j].text == "U" && glued(toks, j, j+1) && sql[toks[j+1].from:toks[j+1].to] == "&" && glued(toks, j+1, j+2) && toks[j+2].kind == tokString {
		return j + 2
	}
	return -1
}

// glued says toks[b] exists and starts where toks[a] ends.
func glued(toks []token, a, b int) bool { return b < len(toks) && toks[a].to == toks[b].from }
