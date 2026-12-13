package classify

import "slices"

type tokenKind uint8

const (
	tokWord   tokenKind = iota // keyword or bare identifier, text in upper case
	tokOpen                    // (
	tokClose                   // )
	tokString                  // a string literal: '...', a MySQL "..." or a dollar-quoted body
	tokOther                   // a quoted identifier, a number or punctuation
)

// backQuoted is the text of a back-quoted MySQL name: its content is never read,
// but a rule can tell it from a number or punctuation.
const backQuoted = "`"

// token is one lexical item. from and to are its byte offsets in the input.
type token struct {
	kind     tokenKind
	text     string
	depth    int
	from, to int
}

// rawStmt is one statement as the scanner saw it.
type rawStmt struct {
	start, end int
	toks       []token
	// exec: it holds a MySQL executable comment (/*! ... */ or /*M! ... */), real
	// SQL the tokenizer does not read. bad: a quote or comment is not closed.
	exec, bad bool
}

// variant is one reading of the lexically ambiguous parts of a dialect: whether
// a backslash escapes in every single-quoted string (PostgreSQL with
// standard_conforming_strings off; MySQL unless NO_BACKSLASH_ESCAPES) and whether
// a double quote opens an identifier (MySQL with ANSI_QUOTES).
type variant struct{ backslash, dqIdent bool }

// variants lists the readings a server could be set to use. The first is the
// default of the dialect.
func variants(d Dialect) []variant {
	if d == MySQL {
		return []variant{{true, false}, {false, false}, {true, true}, {false, true}}
	}
	return []variant{{false, false}, {true, false}}
}

type scanner struct {
	src   string
	d     Dialect
	v     variant
	pos   int
	depth int
	cur   rawStmt
	out   []rawStmt
}

// scan tokenizes src. Whatever it cannot read leaves the statement flagged, never
// silently shorter. The text is read once for every variant the server could be
// set to; when the readings disagree on where a statement ends or on its words,
// the server may see something else than the first reading shows, so every
// statement is flagged (fail closed).
func scan(src string, d Dialect) []rawStmt {
	vs := variants(d)
	first := scanWith(src, d, vs[0])
	for _, v := range vs[1:] {
		if !sameScan(first, scanWith(src, d, v)) {
			for i := range first {
				first[i].bad = true
			}
			break
		}
	}
	return first
}

func scanWith(src string, d Dialect, v variant) []rawStmt {
	s := &scanner{src: src, d: d, v: v}
	for s.pos < len(src) {
		s.step()
	}
	s.finish(len(src))
	return s.out
}

// sameScan says two readings found the same statements with the same tokens.
func sameScan(a, b []rawStmt) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i].end != b[i].end || a[i].exec != b[i].exec || a[i].bad != b[i].bad || !slices.Equal(structure(a[i].toks), structure(b[i].toks)) {
			return false
		}
	}
	return true
}

// structure keeps what the classifier reads: the words and the parentheses with
// their depth. What a quoted item is called (string or identifier) and where it
// ends inside a statement does not change them.
func structure(toks []token) []token {
	out := make([]token, 0, len(toks))
	for _, t := range toks {
		if t.kind == tokWord || t.kind == tokOpen || t.kind == tokClose {
			out = append(out, token{kind: t.kind, text: t.text, depth: t.depth})
		}
	}
	return out
}

// finish closes the current statement at end and starts the next at the one
// after next.
func (s *scanner) finish(end int) {
	s.cur.end = end
	for s.cur.end > s.cur.start && isSpace(s.src[s.cur.end-1]) {
		s.cur.end--
	}
	for s.cur.start < s.cur.end && isSpace(s.src[s.cur.start]) {
		s.cur.start++
	}
	s.out = append(s.out, s.cur)
	s.cur = rawStmt{start: end + 1}
	s.depth = 0
}

func (s *scanner) add(kind tokenKind, text string) {
	s.cur.toks = append(s.cur.toks, token{kind: kind, text: text, depth: s.depth})
}

func (s *scanner) step() {
	start, n := s.pos, len(s.cur.toks)
	s.lex()
	// Every step adds at most one token; it spans what the step consumed.
	if len(s.cur.toks) > n {
		s.cur.toks[n].from, s.cur.toks[n].to = start, s.pos
	}
}

func (s *scanner) lex() {
	c := s.src[s.pos]
	if s.structural(c) || s.comment(c) || s.quote(c) {
		return
	}
	switch {
	case c == '$' && s.d == Postgres && s.dollar():
	case isWordStart(c):
		s.word()
	case s.numberStart(c):
		s.number()
	default:
		// A NUL byte ends a MySQL comment early and the text, so the server may
		// read something else than the scanner does.
		s.cur.bad = s.cur.bad || (s.d == MySQL && c == 0)
		s.add(tokOther, "")
		s.pos++
	}
}

// structural handles white space, the statement end and parentheses.
func (s *scanner) structural(c byte) bool {
	switch {
	case isSpace(c):
		s.pos++
	case c == ';':
		s.finish(s.pos)
		s.pos++
	case c == '(':
		s.add(tokOpen, "(")
		s.depth++
		s.pos++
	case c == ')':
		if s.depth > 0 {
			s.depth--
		}
		s.add(tokClose, ")")
		s.pos++
	default:
		return false
	}
	return true
}

// comment skips a comment and reports whether there was one at pos.
func (s *scanner) comment(c byte) bool {
	switch {
	case s.lineComment():
	case c == '/' && s.peek(1) == '*':
		s.blockComment()
	default:
		return false
	}
	return true
}

// quote skips a quoted string or identifier and reports whether there was one.
func (s *scanner) quote(c byte) bool {
	switch {
	case c == '\'':
		s.quoted('\'', tokString, s.backslashEscapes())
	case c == '"':
		s.dqQuote()
	case c == '`' && s.d == MySQL:
		s.quoted('`', tokOther, false)
		s.cur.toks[len(s.cur.toks)-1].text = backQuoted
	default:
		return false
	}
	return true
}

// numberStart: a digit, or a dot and a digit (.5), starts a number. A dot after
// an identifier is no exception: reading it as a number only adds a token.
func (s *scanner) numberStart(c byte) bool { return isDigit(c) || (c == '.' && isDigit(s.peek(1))) }

func (s *scanner) peek(n int) byte {
	if s.pos+n < len(s.src) {
		return s.src[s.pos+n]
	}
	return 0
}

// lineComment skips a -- or # comment and reports whether there was one. The
// rules are the servers' own (PostgreSQL scan.l, MySQL and MariaDB sql_lex.cc,
// each checked live):
//   - PostgreSQL: -- always starts one and either \n or \r ends it. # is an operator.
//   - MySQL and MariaDB: # starts one; -- starts one only at the end of the text or
//     before a byte that is white space or a control character (0x01-0x20 and
//     0x7f). Only \n ends it, a \r does not. A NUL byte ends it, a NUL after --
//     breaks the statement, and a byte of 0x80 or more after -- is white space in
//     some client character sets (latin1 0xa0, cp1250 0x80, hp8 ...) and not in
//     others, so the reading is unknown: the statement is flagged, never read.
func (s *scanner) lineComment() bool {
	c := s.src[s.pos]
	switch {
	case c == '-' && s.peek(1) == '-':
		if s.d == MySQL && !s.dashStartsComment() {
			return false
		}
	case c == '#' && s.d == MySQL:
	default:
		return false
	}
	for s.pos < len(s.src) && !s.endsLine(s.src[s.pos]) {
		if s.d == MySQL && s.src[s.pos] == 0 {
			s.cur.bad = true
		}
		s.pos++
	}
	return true
}

func (s *scanner) endsLine(c byte) bool {
	return c == '\n' || (s.d == Postgres && c == '\r')
}

// dashStartsComment says whether the MySQL -- at pos begins a comment.
func (s *scanner) dashStartsComment() bool {
	if s.pos+2 >= len(s.src) {
		return true
	}
	switch c := s.src[s.pos+2]; {
	case c == 0:
		s.cur.bad = true
		return true
	case c <= ' ' || c == 0x7f:
		return true
	case c >= 0x80:
		s.cur.bad = true
	}
	return false
}

// dqQuote skips a double-quoted item: an identifier, except in MySQL where it is
// a string unless the variant reads it as an identifier (ANSI_QUOTES).
func (s *scanner) dqQuote() {
	if s.d == MySQL && !s.v.dqIdent {
		s.quoted('"', tokString, s.v.backslash)
		return
	}
	s.quoted('"', tokOther, false)
}

// executableComment says the comment at pos is MySQL's /*! ... */ or MariaDB's
// /*M! ... */: SQL the server runs.
func (s *scanner) executableComment() bool {
	return s.d == MySQL && (s.peek(2) == '!' || (s.peek(2) == 'M' && s.peek(3) == '!'))
}

func (s *scanner) blockComment() {
	if s.executableComment() {
		s.cur.exec = true
	}
	depth := 1
	s.pos += 2
	for s.pos < len(s.src) {
		switch {
		case s.d == Postgres && s.src[s.pos] == '/' && s.peek(1) == '*':
			depth++
			s.pos += 2
		case s.src[s.pos] == '*' && s.peek(1) == '/':
			depth--
			s.pos += 2
			if depth == 0 {
				return
			}
		default:
			if s.d == MySQL && s.src[s.pos] == 0 {
				s.cur.bad = true
			}
			s.pos++
		}
	}
	s.cur.bad = true
}

// backslashEscapes says whether a single-quoted string at pos treats a backslash
// as an escape: in an E'...' string always, otherwise as the variant says.
func (s *scanner) backslashEscapes() bool {
	if s.v.backslash {
		return true
	}
	if s.d == MySQL {
		return false
	}
	if s.pos == 0 || (s.src[s.pos-1] != 'E' && s.src[s.pos-1] != 'e') {
		return false
	}
	return s.pos == 1 || !isWordChar(s.src[s.pos-2])
}

// quoted skips a quoted string or identifier; a doubled quote is an escaped one.
func (s *scanner) quoted(q byte, kind tokenKind, backslash bool) {
	s.add(kind, "")
	s.pos++
	for s.pos < len(s.src) {
		c := s.src[s.pos]
		switch {
		case backslash && c == '\\':
			s.pos += 2
		case c == q && s.peek(1) == q:
			s.pos += 2
		case c == q:
			s.pos++
			return
		default:
			s.pos++
		}
	}
	s.pos = len(s.src)
	s.cur.bad = true
}

// dollar skips a PostgreSQL dollar-quoted string and reports whether the $ began
// one ($1 is a parameter, and a $ inside an identifier is part of it).
func (s *scanner) dollar() bool {
	if s.pos > 0 && isWordChar(s.src[s.pos-1]) {
		return false
	}
	end := s.pos + 1
	for end < len(s.src) && (isWordChar(s.src[end]) && s.src[end] != '$') {
		end++
	}
	if end >= len(s.src) || s.src[end] != '$' || (end > s.pos+1 && isDigit(s.src[s.pos+1])) {
		return false
	}
	tag := s.src[s.pos : end+1]
	s.add(tokString, "")
	rest := s.src[end+1:]
	for i := 0; i+len(tag) <= len(rest); i++ {
		if rest[i:i+len(tag)] == tag {
			s.pos = end + 1 + i + len(tag)
			return true
		}
	}
	s.pos = len(s.src)
	s.cur.bad = true
	return true
}

func (s *scanner) word() {
	start := s.pos
	for s.pos < len(s.src) && isWordChar(s.src[s.pos]) {
		s.pos++
	}
	s.add(tokWord, upper(s.src[start:s.pos]))
}

func upper(w string) string {
	b := []byte(w)
	for i, c := range b {
		if c >= 'a' && c <= 'z' {
			b[i] = c - 'a' + 'A'
		}
	}
	return string(b)
}

func isSpace(c byte) bool {
	return c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\f' || c == '\v'
}
func isDigit(c byte) bool     { return c >= '0' && c <= '9' }
func isBinDigit(c byte) bool  { return c == '0' || c == '1' }
func isHexDigit(c byte) bool  { return isDigit(c) || (c|0x20 >= 'a' && c|0x20 <= 'f') }
func isWordStart(c byte) bool { return c == '_' || c >= 0x80 || (c|0x20 >= 'a' && c|0x20 <= 'z') }
func isWordChar(c byte) bool  { return isWordStart(c) || isDigit(c) || c == '$' }
