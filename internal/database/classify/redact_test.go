package classify

import (
	"strings"
	"testing"
)

const ph = "'«redacted»'"

type redactCase struct {
	name string
	sql  string
	d    Dialect
	want string
}

func TestRedactTable(t *testing.T) {
	t.Parallel()
	for _, set := range [][]redactCase{redactKeywordCases(), redactFormCases()} {
		for _, tc := range set {
			got, changed := Redact(tc.sql, tc.d, func(s string) bool { return strings.Contains(s, "AKIAABCDEFGHIJKLMNOP") })
			if got != tc.want || changed != (got != tc.sql) {
				t.Errorf("%s:\n got %q (changed %v)\nwant %q", tc.name, got, changed, tc.want)
			}
			if strings.Contains(got, "hunter2") {
				t.Errorf("%s: the secret survived: %q", tc.name, got)
			}
		}
	}
}

func redactKeywordCases() []redactCase {
	return []redactCase{
		{"pg password", "CREATE ROLE u PASSWORD 'hunter2'", Postgres, "CREATE ROLE u PASSWORD " + ph},
		{"pg encrypted password", "CREATE ROLE u WITH ENCRYPTED PASSWORD 'hunter2' LOGIN", Postgres, "CREATE ROLE u WITH ENCRYPTED PASSWORD " + ph + " LOGIN"},
		{"pg unencrypted password", "ALTER ROLE u UNENCRYPTED PASSWORD 'hunter2'", Postgres, "ALTER ROLE u UNENCRYPTED PASSWORD " + ph},
		{"identified by", "CREATE USER u IDENTIFIED BY 'hunter2'", MySQL, "CREATE USER u IDENTIFIED BY " + ph},
		{"identified with by", "CREATE USER u IDENTIFIED WITH caching_sha2_password BY 'hunter2'", MySQL, "CREATE USER u IDENTIFIED WITH caching_sha2_password BY " + ph},
		{"identified with quoted plugin as", "CREATE USER u IDENTIFIED WITH 'mysql_native_password' AS 'hash'", MySQL, "CREATE USER u IDENTIFIED WITH 'mysql_native_password' AS " + ph},
		{"set password for", "SET PASSWORD FOR 'u'@'h' = 'hunter2'", MySQL, "SET PASSWORD FOR 'u'@'h' = " + ph},
		{"set password", "SET PASSWORD = 'hunter2'", MySQL, "SET PASSWORD = " + ph},
		{"password function", "SET PASSWORD = PASSWORD('hunter2')", MySQL, "SET PASSWORD = PASSWORD(" + ph + ")"},
		{"old password function", "SELECT OLD_PASSWORD('hunter2'), 'keep'", MySQL, "SELECT OLD_PASSWORD(" + ph + "), 'keep'"},
		{"alter user replace", "ALTER USER u IDENTIFIED BY 'new' REPLACE 'old'", MySQL, "ALTER USER u IDENTIFIED BY " + ph + " REPLACE " + ph},
		{"replace outside alter", "SELECT REPLACE('a', 'b', 'c')", MySQL, "SELECT REPLACE('a', 'b', 'c')"},
		{"master password", "CHANGE MASTER TO MASTER_PASSWORD = 'hunter2'", MySQL, "CHANGE MASTER TO MASTER_PASSWORD = " + ph},
		{"source password", "CHANGE REPLICATION SOURCE TO SOURCE_PASSWORD='hunter2'", MySQL, "CHANGE REPLICATION SOURCE TO SOURCE_PASSWORD=" + ph},
		{"start replica password", "START REPLICA PASSWORD = 'hunter2'", MySQL, "START REPLICA PASSWORD = " + ph},
		{
			"fdw options", "CREATE USER MAPPING FOR u SERVER s OPTIONS (user 'a', password 'hunter2', sslpassword 'x', passfile '/p')", Postgres,
			"CREATE USER MAPPING FOR u SERVER s OPTIONS (user 'a', password " + ph + ", sslpassword " + ph + ", passfile " + ph + ")",
		},
		{"password in a literal", "SELECT 'host=h password=hunter2 dbname=x'", Postgres, "SELECT " + ph},
		{"password in a dollar body", "DO $f$ connect password=hunter2 $f$", Postgres, "DO " + ph},
		{"secret scanner on a literal", "SELECT 'AKIAABCDEFGHIJKLMNOP', 'fine'", Postgres, "SELECT " + ph + ", 'fine'"},
		{"secret scanner on a dollar body", "SELECT $$AKIAABCDEFGHIJKLMNOP$$", Postgres, "SELECT " + ph},
		{"a password keyword in a string is not a keyword", "SELECT 'PASSWORD', 'x'", Postgres, "SELECT 'PASSWORD', 'x'"},
		{"two statements, one secret", "SELECT 1; CREATE ROLE u PASSWORD 'p'", Postgres, "SELECT 1; CREATE ROLE u PASSWORD " + ph},
		{"nothing to hide", "SELECT * FROM t WHERE a = 'x'", Postgres, "SELECT * FROM t WHERE a = 'x'"},
	}
}

// redactFormCases are the spellings of a literal and the places a secret hides.
func redactFormCases() []redactCase {
	return []redactCase{
		{"E prefix", "CREATE ROLE u PASSWORD E'hunter2'", Postgres, "CREATE ROLE u PASSWORD " + ph},
		{"N prefix", "CREATE USER u IDENTIFIED BY N'hunter2'", MySQL, "CREATE USER u IDENTIFIED BY " + ph},
		{"charset introducer", "CREATE USER u IDENTIFIED BY _utf8mb4'hunter2'", MySQL, "CREATE USER u IDENTIFIED BY " + ph},
		{"hex and bit prefixes", "SET PASSWORD = X'68756e74657232'", MySQL, "SET PASSWORD = " + ph},
		{"U& prefix", "CREATE ROLE u PASSWORD U&'hunter2'", Postgres, "CREATE ROLE u PASSWORD " + ph},
		{"adjacent literals concatenate", "CREATE USER u IDENTIFIED BY 'hun' 'ter2'", MySQL, "CREATE USER u IDENTIFIED BY " + ph + " " + ph},
		{"quoted option name", `CREATE SERVER s OPTIONS ("password" 'hunter2', "SSLPassword" 'x')`, Postgres, `CREATE SERVER s OPTIONS ("password" ` + ph + `, "SSLPassword" ` + ph + `)`},
		{"backtick password name", "SELECT `password` 'hunter2'", MySQL, "SELECT `password` " + ph},
		{"password assignment with spaces", "SELECT 'host=h password = hunter2'", Postgres, "SELECT " + ph},
		{"url credentials", "SELECT 'postgres://app:hunter2@db/x'", Postgres, "SELECT " + ph},
		{"url without credentials", "SELECT 'https://example.com/x'", Postgres, "SELECT 'https://example.com/x'"},
		{"mariadb identified via using", "CREATE USER u IDENTIFIED VIA mysql_native_password USING 'hunter2'", MySQL, "CREATE USER u IDENTIFIED VIA mysql_native_password USING " + ph},
		{"mariadb using password function", "CREATE USER u IDENTIFIED VIA mysql_native_password USING PASSWORD('hunter2')", MySQL, "CREATE USER u IDENTIFIED VIA mysql_native_password USING PASSWORD(" + ph + ")"},
		{"mariadb or chain of plugins", "CREATE USER u IDENTIFIED VIA mysql_native_password USING 'h1' OR plugin USING 'hunter2'", MySQL, "CREATE USER u IDENTIFIED VIA mysql_native_password USING " + ph + " OR plugin USING " + ph},
		{"hex literal after a password keyword", "SET PASSWORD = 0x68756e74657232", MySQL, "SET PASSWORD = " + ph},
		{"unicode escaped identifier", `CREATE SERVER s OPTIONS (U&"passwor\0064" 'hunter2')`, Postgres, `CREATE SERVER s OPTIONS (U&"passwor\0064" ` + ph + `)`},
		{"unicode identifier with UESCAPE", `CREATE SERVER s OPTIONS (U&"passwor!0064" UESCAPE '!' 'hunter2')`, Postgres, `CREATE SERVER s OPTIONS (U&"passwor!0064" UESCAPE '!' ` + ph + `)`},
		{"identifier with a doubled quote is not a keyword", `CREATE SERVER s OPTIONS ("pass""word" 'x')`, Postgres, `CREATE SERVER s OPTIONS ("pass""word" 'x')`},
		{"concatenated literals", "CREATE ROLE u PASSWORD 'hun' || 'ter2'", Postgres, "CREATE ROLE u PASSWORD " + ph + " || " + ph},
		{"unterminated statement with a password is withheld", "CREATE ROLE u PASSWORD 'abc", Postgres, redactedStatement},
		{"unterminated lower case", "alter user u identified by 'abc", MySQL, redactedStatement},
		{"executable comment with a password", "/*!50000 CREATE USER u IDENTIFIED BY 'x' */", MySQL, redactedStatement},
		{"ambiguous quoting with a password", `SELECT 'a\' , ' PASSWORD 'x' --'`, Postgres, redactedStatement},
		{"unterminated without a keyword is kept", sqlUnclosed, Postgres, sqlUnclosed},
	}
}

func TestRedactWithoutScanner(t *testing.T) {
	t.Parallel()
	if got, changed := Redact("SELECT 'AKIAABCDEFGHIJKLMNOP'", Postgres, nil); changed || got != "SELECT 'AKIAABCDEFGHIJKLMNOP'" {
		t.Fatalf("a nil scanner redacted: %q", got)
	}
}

func FuzzRedact(f *testing.F) {
	for _, seed := range []string{"CREATE ROLE u PASSWORD 'x'", "SET PASSWORD = PASSWORD('x", "$a$ password=x $a$", "IDENTIFIED WITH 'p' AS", "OPTIONS (password"} {
		f.Add(seed)
	}
	f.Fuzz(func(t *testing.T, sql string) {
		for _, d := range []Dialect{Postgres, MySQL} {
			out, changed := Redact(sql, d, nil)
			if !changed && out != sql {
				t.Fatalf("unchanged flag is wrong for %q", sql)
			}
		}
	})
}
