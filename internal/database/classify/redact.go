package classify

import (
	"regexp"
	"strings"
)

// Placeholders of Redact.
const (
	redactedLiteral   = "'«redacted»'"
	redactedStatement = "-- statement withheld: it may hold a password"
)

var passwordAssign = regexp.MustCompile(`(?i)password=\S+`)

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

// secretSpans lists the literals of a statement to hide, in order.
func secretSpans(sql string, toks []token, isSecret func(string) bool) [][2]int {
	hide := map[int]bool{}
	for i, t := range toks {
		switch {
		case t.kind == tokString && literalLooksSecret(sql, &t, isSecret):
			hide[i] = true
		case t.kind == tokWord:
			markAfterKeyword(toks, i, sql, hide)
		}
	}
	var spans [][2]int
	for i, t := range toks {
		if hide[i] {
			spans = append(spans, [2]int{t.from, t.to})
		}
	}
	return spans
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
	return passwordAssign.MatchString(content) || (isSecret != nil && isSecret(content))
}

// markAfterKeyword hides the literals that a credential keyword at toks[i] names.
func markAfterKeyword(toks []token, i int, sql string, hide map[int]bool) {
	w := toks[i].text
	switch {
	case isPasswordWord(w):
		markPassword(toks, i, sql, hide)
	case w == "IDENTIFIED":
		// IDENTIFIED BY 'x', IDENTIFIED WITH plugin BY 'x' or AS 'x'.
		for j := i + 1; j < len(toks) && j <= i+4; j++ {
			if toks[j].kind == tokWord && (toks[j].text == "BY" || toks[j].text == "AS") {
				markString(toks, j+1, hide)
				return
			}
		}
	case w == "REPLACE" && len(toks) > 0 && toks[0].kind == tokWord && toks[0].text == kwAlter:
		markString(toks, i+1, hide)
	}
}

// markPassword handles PASSWORD 'x', PASSWORD = 'x', PASSWORD FOR user = 'x' and
// PASSWORD('x').
func markPassword(toks []token, i int, sql string, hide map[int]bool) {
	j := i + 1
	if j < len(toks) && toks[j].kind == tokOpen {
		markCall(toks, j, hide)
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
	markString(toks, j, hide)
}

// markCall hides every string between the parentheses that open at toks[j].
func markCall(toks []token, j int, hide map[int]bool) {
	depth := toks[j].depth
	for ; j < len(toks); j++ {
		if toks[j].kind == tokClose && toks[j].depth <= depth {
			return
		}
		markString(toks, j, hide)
	}
}

func isEquals(t token, sql string) bool { return t.kind == tokOther && sql[t.from:t.to] == "=" }

func markString(toks []token, j int, hide map[int]bool) {
	if j < len(toks) && toks[j].kind == tokString {
		hide[j] = true
	}
}
