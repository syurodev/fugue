package classify

import "testing"

// The number rules below were read from the server sources (MySQL and MariaDB
// sql_lex.cc) and confirmed live on MySQL 8.4 and MariaDB 11.8 (FUG-309): a number
// is digits[.digits][e[+-]digits] with a leading or trailing dot allowed, and the
// token ends there, so a keyword glued behind it is a keyword. 0x and 0b numbers
// end at the first byte that is not a digit of their base. An integer, an
// exponent mark without digits or a radix number with an identifier character
// glued to it is one identifier (error 1064 for 1INTO, 0x1INTO, 1eINTO).
// PostgreSQL 17 rejects glued text; 14 and older split it, so it is unknown.

func gluedNumbers() []string {
	return []string{
		"1e1", "1E1", "1e+1", "1e-1", "2.5", "1.", ".5", "1.5e1", "1.e1", ".5e1", "0e1", "0.5", "1.5E+10",
	}
}

func TestMySQLNumberEndsWhereTheServerEndsIt(t *testing.T) {
	t.Parallel()
	for _, num := range gluedNumbers() {
		for _, tail := range []string{
			"INTO @v", "INTO OUTFILE '/tmp/x'", "INTO DUMPFILE '/tmp/x'",
		} {
			sql := "SELECT " + num + tail
			t.Run(sql, func(t *testing.T) {
				t.Parallel()
				if got := Classify(sql, MySQL); got != Write {
					t.Fatalf("Classify(%q) = %s, want write", sql, got)
				}
			})
		}
		for _, tail := range []string{sqlForUpdate, "FOR SHARE", "LOCK IN SHARE MODE"} {
			sql := "SELECT " + num + tail
			t.Run(sql, func(t *testing.T) {
				t.Parallel()
				if got := Classify(sql, MySQL); got == Read {
					t.Fatalf("Classify(%q) = read for a locking clause", sql)
				}
			})
		}
	}
}

func TestMySQLNumberCases(t *testing.T) {
	t.Parallel()
	cases := []kindCase{
		// One identifier: no keyword, the server answers 1064.
		{"integer glued", "SELECT 1INTO @v", MySQL, Read},
		{"hex glued", "SELECT 0x1INTO @v", MySQL, Read},
		{"bin glued", "SELECT 0b1INTO @v", MySQL, Read},
		{"hex digits end at a non-hex byte", "SELECT 0xGINTO @v", MySQL, Read},
		{"bin digit 2", "SELECT 0b12INTO @v", MySQL, Read},
		{"exponent without digits", "SELECT 1eINTO @v", MySQL, Read},
		{"exponent sign without digits is flagged", "SELECT 1e+INTO @v", MySQL, Unknown},
		{"real with exponent mark and no digits", "SELECT 1.5eINTO @v", MySQL, Unknown},
		{"uppercase hex prefix is an identifier", "SELECT 0X1F INTO @v", MySQL, Write},
		{"uppercase hex prefix glued", "SELECT 0X1FINTO @v", MySQL, Read},
		{"uppercase bin prefix glued", "SELECT 0B1INTO @v", MySQL, Read},
		{"octal prefix is an identifier", "SELECT 0o17INTO @v", MySQL, Read},
		{"octal prefix spaced", "SELECT 0o17 INTO @v", MySQL, Write},
		{"underscore glued", "SELECT 1_INTO @v", MySQL, Read},
		{"dollar glued", "SELECT 1$INTO @v", MySQL, Read},
		{"a table named like a number", "SELECT * FROM 2024_sales", MySQL, Read},
		// Spaces end every token.
		{"spaced integer", "SELECT 1 INTO @v", MySQL, Write},
		{"spaced hex", "SELECT 0x1 INTO @v", MySQL, Write},
		{"spaced exponent without digits", "SELECT 1e INTO @v", MySQL, Write},
		{"hex then word is not a hex number", "SELECT 0x1F FROM t", MySQL, Read},
		{"bin number", "SELECT 0b101 FROM t", MySQL, Read},
		// The number ends and a new word starts.
		{"real then word", "SELECT 1.5xINTO @v", MySQL, Read},
		{"exponent then word", "SELECT 1e1xINTO @v", MySQL, Read},
		{"second dot starts a number", "SELECT 1.5.5INTO @v", MySQL, Write},
		{"leading dot after a word", "SELECT t.5INTO @v", MySQL, Write},
		{"dot after a paren", "SELECT (1).5INTO @v", MySQL, Write},
		{"for update glued", "SELECT 1.0FOR UPDATE", MySQL, Write},
		{"for update glued to an exponent", "SELECT a FROM t WHERE a = 1e1FOR UPDATE", MySQL, Write},
		{"lock in share mode glued", "SELECT a FROM t WHERE a = 1.0LOCK IN SHARE MODE", MySQL, Write},
		{"integer glued to for update", "SELECT a FROM t WHERE a = 1FOR UPDATE", MySQL, Read},
		{"number in a hidden position", "SELECT 1 + 1e1INTO @v", MySQL, Write},
		{"comment after a glued keyword", "SELECT 1e1INTO/**/@v", MySQL, Write},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if got := Classify(tc.sql, tc.d); got != tc.want {
				t.Fatalf("Classify(%q) = %s, want %s", tc.sql, got, tc.want)
			}
		})
	}
}

func TestPostgresGluedNumberIsUnknown(t *testing.T) {
	t.Parallel()
	cases := []kindCase{
		{"integer glued", "SELECT 1INTO TEMP t", Postgres, Unknown},
		{"real glued", "SELECT 1.5INTO TEMP t", Postgres, Unknown},
		{"exponent glued", "SELECT 1e1INTO TEMP t", Postgres, Unknown},
		{"trailing dot glued", "SELECT 1.INTO TEMP t", Postgres, Unknown},
		{"leading dot glued", "SELECT .5INTO TEMP t", Postgres, Unknown},
		{"hex glued", "SELECT 0x1INTO TEMP t", Postgres, Unknown},
		{"exponent mark glued", "SELECT 1eINTO TEMP t", Postgres, Unknown},
		{"for update glued", "SELECT a FROM t WHERE a = 1.0FOR UPDATE", Postgres, Unknown},
		{"for share glued", "SELECT a FROM t WHERE a = 1FOR SHARE", Postgres, Unknown},
		{"spaced integer", "SELECT 1 INTO TEMP t", Postgres, Write},
		{"underscore after the prefix", "SELECT 0x_1, 0X1F, 0B1, 0O7 FROM t", Postgres, Read},
		{"uppercase prefix glued", "SELECT 0X1FINTO TEMP t", Postgres, Unknown},
		{"dot e dash dash", "SELECT 1.e-- 1 INTO TEMP t", Postgres, Unknown},
		{"plain numbers", "SELECT 1, 1.5, .5, 1e10, 1.5e-3, 1., 0x1F, 0b101, 0o17, 1_000 FROM t", Postgres, Read},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if got := Classify(tc.sql, tc.d); got != tc.want {
				t.Fatalf("Classify(%q) = %s, want %s", tc.sql, got, tc.want)
			}
		})
	}
}

// MY_LEX_REAL drops the number, the e, the sign and one more byte when a dot number
// has an e or E without exponent digits, and reads that byte on its own: on MySQL
// 8.4 SELECT 1.e-- 1 INTO @v is SELECT -1 INTO @v (MariaDB answers 1064). The
// scanner would see a comment that hides the INTO, so every such form is unknown.
func TestMySQLDroppedNumberTextIsUnknown(t *testing.T) {
	t.Parallel()
	cases := []kindCase{
		{"dot e dash dash", "SELECT 1.e-- 1 INTO @v", MySQL, Unknown},
		{"leading dot", "SELECT .5e-- 1 INTO @v", MySQL, Unknown},
		{"upper E", "SELECT 1.5E-- 1 INTO @v", MySQL, Unknown},
		{"tab after the dashes", "SELECT 1.e--\t1 INTO @v", MySQL, Unknown},
		{"CR after the dashes", "SELECT .5E--\r1 INTO @v", MySQL, Unknown},
		{"operand of a sum", "SELECT 1 + 1.e-- 1 INTO @v", MySQL, Unknown},
		{"dash dash minus", "SELECT 1.5e-- -1 INTO @v", MySQL, Unknown},
		{"in a subquery", "(SELECT 1.e-- 1 INTO @v)", MySQL, Unknown},
		{"in a CTE", "WITH c AS (SELECT 1) SELECT 1.e-- 1 INTO @v", MySQL, Unknown},
		{"with a lock", "SELECT 1.e-- 1 INTO @v FOR UPDATE", MySQL, Unknown},
		{"bare dot e", "SELECT 1.e", MySQL, Unknown},
		{"dot e plus", "SELECT 1.e+", MySQL, Unknown},
		{"dot e minus", "SELECT .5e-", MySQL, Unknown},
		{"integer e plus", "SELECT 1e+-- 1", MySQL, Unknown},
		{"valid exponent is not flagged", "SELECT 1.e1, 1.5E-2, 1e1 FROM t", MySQL, Read},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if got := Classify(tc.sql, tc.d); got != tc.want {
				t.Fatalf("Classify(%q) = %s, want %s", tc.sql, got, tc.want)
			}
		})
	}
}
