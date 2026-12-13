package classify

import (
	"fmt"
	"strings"
	"testing"
)

const sqlForUpdate = "FOR UPDATE"

// The comment rules below were read from the server sources (PostgreSQL scan.l,
// MySQL and MariaDB sql_lex.cc) and confirmed live on PostgreSQL 17, MySQL 8.4 and
// MariaDB 11.8 by sending SELECT 1 --<byte>x for every byte (FUG-308):
//   - PostgreSQL: -- is a comment before any byte; \n and \r end it.
//   - MySQL and MariaDB: -- is a comment at the end of the text and before 0x01-0x20
//     and 0x7f; \n alone ends it (a \r does not); 0x00 and 0x80-0xff after it depend
//     on the connection's character set, so the reading is unknown.

// dashBytes are the bytes the injection tests put after --.
func dashBytes() []byte {
	out := make([]byte, 0, 0x21+10)
	for b := range 0x21 {
		out = append(out, byte(b))
	}
	return append(out, '!', 'x', '-', 0x7e, 0x7f, 0x80, 0x85, 0xa0, 0xc3, 0xff)
}

// mysqlDashComment says what the servers did with -- before b: a comment, not one,
// or a reading that depends on the connection (unknown).
func mysqlDashComment(b byte) string {
	switch {
	case b == 0 || b >= 0x80:
		return "unknown"
	case b <= ' ' || b == 0x7f:
		return "comment"
	}
	return "code"
}

// hiddenWrite is a statement whose INTO @v sits behind --<b>'<newline>. When the
// server reads the -- as a comment the quote is hidden and the INTO runs; when it
// does not, the quote opens a string that swallows the INTO.
func hiddenWrite(b byte) string {
	return "SELECT 7 --" + string([]byte{b}) + "'\n INTO @v #'"
}

func TestMySQLDashByteTable(t *testing.T) {
	t.Parallel()
	for _, b := range dashBytes() {
		t.Run(fmt.Sprintf("%#02x", b), func(t *testing.T) {
			t.Parallel()
			want := Write
			switch {
			case mysqlDashComment(b) == "unknown":
				want = Unknown
			case b == '\n', mysqlDashComment(b) == "code":
				// \n ends the comment at once, so the quote opens a string that
				// swallows the INTO; any other byte is no comment, same result.
				want = Read
			}
			if got := Classify(hiddenWrite(b), MySQL); got != want {
				t.Fatalf("Classify(%q, MySQL) = %s, want %s", hiddenWrite(b), got, want)
			}
		})
	}
}

func TestPostgresDashByteTable(t *testing.T) {
	t.Parallel()
	for _, b := range dashBytes() {
		t.Run(fmt.Sprintf("%#02x", b), func(t *testing.T) {
			t.Parallel()
			want := Write
			if b == '\n' || b == '\r' {
				want = Read // the comment ends at once; the quote swallows the INTO
			}
			sql := "SELECT 7 --" + string([]byte{b}) + "'\n INTO TEMP v\n--'"
			if got := Classify(sql, Postgres); got != want {
				t.Fatalf("Classify(%q, Postgres) = %s, want %s", sql, got, want)
			}
		})
	}
}

func TestDashAtEndOfText(t *testing.T) {
	t.Parallel()
	for _, d := range []Dialect{Postgres, MySQL} {
		if got := Classify("SELECT 1 --", d); got != Read {
			t.Fatalf("dialect %d: a -- at the end of the text = %s, want read", d, got)
		}
	}
}

func lineEndCases() []kindCase {
	return []kindCase{
		{"mysql hash comment survives a CR", "SELECT 1 # a\r INTO @v\n", MySQL, Read},
		{"mysql hash comment ends at LF", "SELECT 1 # a\n INTO @v", MySQL, Write},
		{"mysql dash comment survives a CR", "SELECT 1 -- a\r INTO @v\n", MySQL, Read},
		{"mysql dash comment survives a VT and FF", "SELECT 1 -- a\v\f INTO @v\n", MySQL, Read},
		{"postgres dash comment ends at CR", "SELECT 1 -- a\r INTO TEMP v", Postgres, Write},
		{"postgres dash comment ends at LF", "SELECT 1 -- a\n INTO TEMP v", Postgres, Write},
		{"postgres dash comment ends at neither VT nor FF", "SELECT 1 -- a\v INTO TEMP v\n", Postgres, Read},
		{"postgres dash needs no space", "SELECT 1--x INTO TEMP v\n", Postgres, Read},
		{"postgres dash before DEL", "SELECT 1 --\x7f'\n INTO TEMP v\n--'", Postgres, Write},
		{"nul after mysql dash", "SELECT 1 --\x00\n INTO @v", MySQL, Unknown},
		{"nul inside a mysql line comment", "SELECT 1 -- a\x00 INTO @v\n", MySQL, Unknown},
		{"nul inside a mysql hash comment", "SELECT 1 # a\x00 INTO @v\n", MySQL, Unknown},
		{"nul inside a mysql block comment", "SELECT 1 /* \x00 */ INTO @v", MySQL, Unknown},
		{"nul in mysql code", "SELECT 1 \x00 INTO @v", MySQL, Unknown},
		{"nul inside a mysql string is data", "SELECT 'a\x00b' INTO @v", MySQL, Write},
		{"high byte after mysql dash depends on the charset", "SELECT 1 --\xa0'\n INTO @v #'", MySQL, Unknown},
		{"hash is a comment in mariadb too", "SELECT 1 #'\n INTO @v #'", MySQL, Write},
	}
}

func blockCommentCases() []kindCase {
	return []kindCase{
		{"quote inside a block comment is data", "SELECT 1 /* ' */ INTO @v", MySQL, Write},
		{"quote inside a postgres block comment", "SELECT 1 /* ' */ INTO TEMP v", Postgres, Write},
		{"double quote inside a block comment", "SELECT 1 /* \" */ INTO @v", MySQL, Write},
		{"backtick inside a block comment", "SELECT 1 /* ` */ INTO @v", MySQL, Write},
		{"quote inside a line comment", "SELECT 1 -- '\n INTO @v", MySQL, Write},
		{"unterminated block comment in mysql", "SELECT 1 /* INTO @v", MySQL, Unknown},
		{"unterminated block comment after a write", "UPDATE t SET a = 1 /* x", Postgres, Unknown},
		{"unterminated nested postgres comment", "SELECT 1 /* a /* b */ INTO TEMP v", Postgres, Unknown},
		{"nested postgres comment closed", "SELECT 1 /* a /* b */ c */ INTO TEMP v", Postgres, Write},
		{"mysql comment closes at the first end", "SELECT 1 /* a /* b */ INTO @v", MySQL, Write},
		{"mysql hint", "SELECT /*+ MAX_EXECUTION_TIME(1) */ 1 INTO @v", MySQL, Write},
		{"mysql hint hides nothing", "SELECT /*+ ' */ 1", MySQL, Read},
		{"mysql version comment with digits", "SELECT 1 /*!50000 INTO @v */", MySQL, Unknown},
		{"mysql version comment without digits", "SELECT 1 /*! INTO @v */", MySQL, Unknown},
		{"mariadb comment with digits", "SELECT 1 /*M!100100 INTO @v */", MySQL, Unknown},
		{"version comment after a hash comment line", "SELECT 1 #\n/*! INTO @v */", MySQL, Unknown},
		{"postgres bang comment is plain", "SELECT 1 /*! INTO TEMP v */", Postgres, Read},
		{"postgres M bang comment is plain", "SELECT 1 /*M! INTO TEMP v */", Postgres, Read},
		{"postgres plus comment is plain", "SELECT /*+ x */ 1", Postgres, Read},
	}
}

func TestCommentRules(t *testing.T) {
	t.Parallel()
	for _, set := range [][]kindCase{lineEndCases(), blockCommentCases()} {
		for _, tc := range set {
			t.Run(tc.name, func(t *testing.T) {
				t.Parallel()
				if got := Classify(tc.sql, tc.d); got != tc.want {
					t.Fatalf("Classify(%q) = %s, want %s", tc.sql, got, tc.want)
				}
			})
		}
	}
}

// writeTails are statements whose tail makes them a write; a comment injected
// between the two must never turn the kind into read.
func writeTails(d Dialect) [][2]string {
	const sel, selFrom = "SELECT 7", "SELECT 7 FROM t"
	if d == MySQL {
		return [][2]string{
			{sel, "INTO @v"},
			{sel, "INTO OUTFILE '/tmp/x'"},
			{sel, "INTO DUMPFILE '/tmp/x'"},
			{selFrom, sqlForUpdate},
			{selFrom, "LOCK IN SHARE MODE"},
			{"UPDATE t", "SET a = 1"},
		}
	}
	return [][2]string{{sel, "INTO TEMP v"}, {selFrom, sqlForUpdate}, {selFrom, "FOR SHARE"}, {"UPDATE t", "SET a = 1"}}
}

// injections lists comment openers followed by a quote that the comment is meant
// to hide and a newline that ends it.
func injections() []string {
	bytes := dashBytes()
	out := make([]string, 0, 2*len(bytes))
	for _, b := range bytes {
		out = append(out, "--"+string([]byte{b})+"'\n", "#"+string([]byte{b})+"'\n")
	}
	return out
}

// checkInjection: the quote of the injection either sits in a comment, so the
// tail stays visible, or opens a string that never closes; neither reads as read.
func checkInjection(t *testing.T, d Dialect, head, tail, inj string) {
	t.Helper()
	for _, sql := range []string{head + " " + inj + tail, head + inj + " " + tail} {
		if got := Classify(sql, d); got == Read {
			t.Fatalf("Classify(%q, dialect %d) = read for a write", sql, d)
		}
	}
}

func TestInjectedCommentsNeverReadAsRead(t *testing.T) {
	t.Parallel()
	for _, d := range []Dialect{MySQL, Postgres} {
		for _, ht := range writeTails(d) {
			for _, inj := range injections() {
				checkInjection(t, d, ht[0], ht[1], inj)
			}
		}
	}
}

func FuzzInjectedComment(f *testing.F) {
	for _, b := range dashBytes() {
		f.Add(b, uint8(0), uint8(0), false)
	}
	f.Fuzz(func(t *testing.T, b, tail, inj uint8, pg bool) {
		d := MySQL
		if pg {
			d = Postgres
		}
		tails := writeTails(d)
		ht := tails[int(tail)%len(tails)]
		opener := []string{"--", "#"}[int(inj)%2]
		checkInjection(t, d, ht[0], ht[1], opener+string([]byte{b})+"'\n")
	})
}

// gluedForms are the numbers the fuzz target glues a keyword to: forms the MySQL
// server ends as a number, which exposes the keyword (FUG-309). PostgreSQL also
// gets the forms MySQL reads as one identifier, because older servers split them.
func gluedForms(pg bool) []string {
	forms := []string{"1e1", "1E1", "1e+1", "1e-1", "2.5", "1.", ".5", "1.5e1", "1.e1", ".5e1", "0e1", "1.0", "0.5"}
	if pg {
		forms = append(forms, "1", "10", "1e", "1e+", "1.5e", "0x1", "0b1", "0xG", "0b12", "1_", "1x", "1.5x")
	}
	return forms
}

func FuzzGluedNumber(f *testing.F) {
	for i := range 20 {
		f.Add(uint8(i), uint8(i), uint8(0), false)
		f.Add(uint8(i), uint8(i), uint8(1), true)
	}
	f.Fuzz(func(t *testing.T, num, tail, pad uint8, pg bool) {
		d := MySQL
		if pg {
			d = Postgres
		}
		forms := gluedForms(pg)
		tails := writeTails(d)
		ht := tails[int(tail)%len(tails)]
		n := forms[int(num)%len(forms)]
		// The number sits where an operand goes, glued to the tail, with and
		// without a comment or white space before it.
		for _, sql := range []string{
			ht[0] + " + " + n + ht[1],
			ht[0] + " " + n + ht[1],
			ht[0] + " /*c*/ " + n + ht[1],
		} {
			if pad%2 == 1 {
				sql = "(" + sql + ")"
			}
			if got := Classify(sql, d); got == Read {
				t.Fatalf("Classify(%q, dialect %d) = read for a write", sql, d)
			}
		}
	})
}

// FuzzNumberTail puts any 1 to 3 bytes behind <base><e><sign> and a write behind
// that. Where the server may drop or merge the text (a dot number with an e and no
// exponent digits on MySQL; any glued e on PostgreSQL) the statement must never
// read as read, whatever the bytes are.
func FuzzNumberTail(f *testing.F) {
	for _, b := range dashBytes() {
		f.Add(uint8(0), uint8(1), uint8(2), b, byte(' '), byte('1'), uint8(0), uint8(0), false)
		f.Add(uint8(1), uint8(0), uint8(2), b, byte('\n'), byte('1'), uint8(2), uint8(1), true)
	}
	bases := []string{"1.", ".5", "3.5", "0.", "2", "1"}
	marks := []string{"e", "E"}
	signs := []string{"", "+", "-"}
	f.Fuzz(func(t *testing.T, base, mark, sign, b1, b2, b3, n, tail uint8, pg bool) {
		d := MySQL
		if pg {
			d = Postgres
		}
		b := bases[int(base)%len(bases)]
		sfx := marks[int(mark)%len(marks)] + signs[int(sign)%len(signs)] + string([]byte{b1, b2, b3}[:1+int(n)%3])
		if validExponent(sfx[1:]) {
			return // a real exponent: the number ends there and the tail stays visible
		}
		if !pg && !strings.Contains(b, ".") && signs[int(sign)%len(signs)] == "" {
			return // 1e is an identifier on MySQL
		}
		tails := writeTails(d)
		ht := tails[int(tail)%len(tails)]
		for _, sql := range []string{ht[0] + " " + b + sfx + " " + ht[1], ht[0] + " + " + b + sfx + "\n" + ht[1]} {
			if got := Classify(sql, d); got == Read {
				t.Fatalf("Classify(%q, dialect %d) = read for a write", sql, d)
			}
		}
	})
}

// validExponent reports whether s starts with [+-]digit, which completes an exponent.
func validExponent(s string) bool {
	if s != "" && (s[0] == '+' || s[0] == '-') {
		s = s[1:]
	}
	return s != "" && s[0] >= '0' && s[0] <= '9'
}
