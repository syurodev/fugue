package classify

import "strings"

// The agent path (D3) refuses a statement that names one of these functions or
// features, whatever its kind: "read" only means "no write keyword", and a
// SELECT can still read a server file, take a lock, sleep or run another
// statement. The check reads the token stream, so a name inside a string or a
// comment never counts, while a quoted identifier is compared after unquoting,
// in upper case, so pg_read_file, PG_READ_FILE and "pg_read_file" are one name.
// It is deliberately blunt: a column that happens to carry such a name is
// refused too (fail closed).

// kwLoad starts MySQL's LOAD DATA.
const kwLoad = "LOAD"

// maxDeniedNameBytes bounds the name Denied reports.
const maxDeniedNameBytes = 64

// Denied returns the first name in sql, as it is written, that the agent path
// never allows (empty when there is none). The text may hold several
// statements; all are read.
func Denied(sql string, d Dialect) string {
	for _, raw := range scan(sql, d) {
		for i := range raw.toks {
			name, ok := nameAt(raw.toks, i, sql)
			if !ok {
				continue
			}
			if deniedAt(raw.toks, i, name, sql, d) {
				return reportable(name)
			}
		}
	}
	return ""
}

// deniedAt applies the denylist of the engine to the name at toks[i].
func deniedAt(toks []token, i int, name, sql string, d Dialect) bool {
	if d == MySQL {
		return deniedMy(name) || isLoadData(toks, i, name) || isMySQLCredentialRef(toks, i, name, sql)
	}
	if deniedPG(name) || isShowSecretSetting(toks, i, name) {
		return true
	}
	// Any function named pg_* is denied unless it is on the reviewed list: the
	// admin functions read files, signal backends, create replication slots and
	// reset statistics, and the core ones that run SQL text (ts_stat, ts_rewrite)
	// would run a denied function inside their argument. A pg_* name that is not
	// called (pg_class, pg_tables, pg_stat_activity) is a catalog and stays open.
	return strings.HasPrefix(name, "PG_") && i+1 < len(toks) && toks[i+1].kind == tokOpen && !pgSafeFunc(name)
}

// isLoadData: LOAD DATA reads a server file into a table.
func isLoadData(toks []token, i int, name string) bool {
	return name == kwLoad && toks[i].kind == tokWord && i+1 < len(toks) && toks[i+1].kind == tokWord && toks[i+1].text == "DATA"
}

// reportable keeps a denied name short and plain, so the refusal text cannot
// carry anything but a name.
func reportable(name string) string {
	var b strings.Builder
	for _, r := range name {
		if b.Len() >= maxDeniedNameBytes {
			break
		}
		if r == '_' || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9') {
			b.WriteRune(r)
		}
	}
	return b.String()
}

// nameAt is the upper-case name of the word, or of the quoted identifier, at
// toks[i].
func nameAt(toks []token, i int, sql string) (string, bool) {
	if toks[i].kind == tokWord {
		return toks[i].text, true
	}
	if toks[i].kind == tokOther {
		return quotedName(toks, i, sql)
	}
	return "", false
}

// Names lists the names of the words and the quoted identifiers of sql, in
// upper case and outside strings and comments.
func Names(sql string, d Dialect) []string {
	var out []string
	for _, raw := range scan(sql, d) {
		for i := range raw.toks {
			if name, ok := nameAt(raw.toks, i, sql); ok {
				out = append(out, name)
			}
		}
	}
	return out
}
