package classify

// number reads one numeric token the way the server's lexer ends it, because a
// keyword glued to a number is a keyword to the server: SELECT 1e1INTO @v writes
// @v (FUG-309). MySQL and MariaDB (sql_lex.cc), confirmed live on 8.4 and 11.8:
//   - digits[.digits][e[+-]digits], with a leading or a trailing dot and an
//     exponent that needs at least one digit; the token ends there and whatever
//     follows starts a new token (1.5INTO, 1.INTO, .5INTO, 1.e1INTO, 1e+1INTO).
//   - 0x and 0b numbers end at the first byte that is not a hex or binary digit.
//   - a number that an identifier character follows without being a real number
//     (1INTO, 1eINTO, 0x1INTO, 0b12) is one identifier, never a keyword.
//
// PostgreSQL 17 rejects a number with word characters glued to it, but 14 and
// older split 123abc in two tokens, so the glued text is flagged: the statement
// is unknown, never read.
func (s *scanner) number() {
	if s.d == MySQL {
		s.mysqlNumber()
		return
	}
	s.postgresNumber()
}

// isNumDigit: PostgreSQL 16 and later accept an underscore inside a number.
func (s *scanner) isNumDigit(c byte) bool { return isDigit(c) || (s.d == Postgres && c == '_') }

func (s *scanner) skip(ok func(byte) bool) int {
	n := 0
	for s.pos < len(s.src) && ok(s.src[s.pos]) {
		s.pos++
		n++
	}
	return n
}

// exponent consumes e[+-]digits when the digits are there.
func (s *scanner) exponent() {
	if c := s.peek(0); c != 'e' && c != 'E' {
		return
	}
	i := 1
	if c := s.peek(1); c == '+' || c == '-' {
		i = 2
	}
	if isDigit(s.peek(i)) {
		s.pos += i
		s.skip(s.isNumDigit)
	}
}

// decimal consumes digits, an optional dot with digits and an optional exponent.
func (s *scanner) decimal() {
	s.skip(s.isNumDigit)
	if s.peek(0) == '.' {
		s.pos++
		s.skip(s.isNumDigit)
	}
	s.exponent()
}

// radix consumes a 0x, 0b (and, on PostgreSQL, 0o) number and reports how many
// digits it had; ok is false when the text is not such a number.
func (s *scanner) radix() (digits int, ok bool) {
	if s.src[s.pos] != '0' {
		return 0, false
	}
	var isRadixDigit func(byte) bool
	prefix := s.peek(1)
	if s.d == Postgres {
		prefix |= 0x20 // PostgreSQL takes 0X1F and 0B1; MySQL reads those as identifiers
	}
	switch prefix {
	case 'x':
		isRadixDigit = isHexDigit
	case 'b':
		isRadixDigit = isBinDigit
	case 'o':
		if s.d != Postgres {
			return 0, false
		}
		isRadixDigit = isDigit
	default:
		return 0, false
	}
	s.pos += 2
	return s.skip(func(c byte) bool { return isRadixDigit(c) || (s.d == Postgres && c == '_') }), true
}

func (s *scanner) mysqlNumber() {
	start := s.pos
	if digits, ok := s.radix(); ok {
		if digits == 0 || isWordChar(s.peek(0)) {
			s.identifier(start)
			return
		}
		s.add(tokOther, "")
		return
	}
	s.decimal()
	s.mysqlDroppedText(s.src[start:s.pos])
	// A plain integer with an identifier character after it, or an exponent mark
	// without digits, is an identifier (a table may be named 2024_sales). A number
	// with a dot or an exponent ends where it ends.
	if isWordChar(s.peek(0)) && !isReal(s.src[start:s.pos]) {
		s.identifier(start)
		return
	}
	s.add(tokOther, "")
}

// mysqlDroppedText flags the one spot where the lexer throws text away. After a
// dot number an e or E that no exponent follows (1.e, .5E, 1.e-, 1.e+) makes the
// server drop the number, the mark, the sign and the next byte, and read that
// byte as a character of its own: 1.e-- 1 INTO @v is SELECT -1 INTO @v on MySQL
// 8.4 while the scanner would see a comment. An integer with an e and a sign
// without digits (1e+) is an identifier, but is flagged for the same reason
// (FUG-309).
func (s *scanner) mysqlDroppedText(num string) {
	c := s.peek(0)
	if c != 'e' && c != 'E' {
		return
	}
	dotted := false
	for i := range len(num) {
		dotted = dotted || num[i] == '.'
	}
	if sign := s.peek(1); dotted || sign == '+' || sign == '-' {
		s.cur.bad = true
	}
}

// isReal reports whether a number text has a dot or an exponent.
func isReal(num string) bool {
	for i := range len(num) {
		if c := num[i]; c == '.' || c == 'e' || c == 'E' {
			return true
		}
	}
	return false
}

// identifier reads the rest of an identifier that began at start.
func (s *scanner) identifier(start int) {
	s.skip(isWordChar)
	s.add(tokWord, upper(s.src[start:s.pos]))
}

func (s *scanner) postgresNumber() {
	if _, ok := s.radix(); !ok {
		s.decimal()
	}
	// Whatever word characters follow are junk to PostgreSQL 17 and a second
	// token to PostgreSQL 14: the server may read a keyword there.
	if isWordChar(s.peek(0)) {
		s.cur.bad = true
		s.skip(isWordChar)
	}
	s.add(tokOther, "")
}
