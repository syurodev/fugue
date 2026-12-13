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

// deniedPG and deniedMy report whether a name is denied on each engine: the
// exact names, and the families that start with a prefix.
func deniedPG(name string) bool {
	switch name {
	case "PG_READ_FILE", "PG_READ_BINARY_FILE", "PG_LS_DIR", "PG_STAT_FILE", "PG_LOGDIR_LS",
		"LO_IMPORT", "LO_EXPORT", "LO_GET", "LOREAD", "LOWRITE",
		kwCopy, "SET_CONFIG", "CURRENT_SETTING", "PG_NOTIFY", "PG_TERMINATE_BACKEND", "PG_CANCEL_BACKEND",
		"PG_RELOAD_CONF", "PG_ROTATE_LOGFILE",
		// Catalogs that hold credentials or the server's files.
		"PG_AUTHID", "PG_SHADOW", "PG_USER_MAPPINGS", "PG_SUBSCRIPTION", "PG_FILE_SETTINGS", "PG_HBA_FILE_RULES", "PG_IDENT_FILE_MAPPINGS":
		return true
	}
	return hasAnyPrefix(name, "DBLINK", "PG_SLEEP", "QUERY_TO_XML", "TABLE_TO_XML", "CURSOR_TO_XML", "SCHEMA_TO_XML", "DATABASE_TO_XML",
		"PG_ADVISORY_", "PG_TRY_ADVISORY_", "LO_", "PG_LS_", "PG_READ_", "PG_REPLICATION_", "PG_LOGICAL_")
}

func deniedMy(name string) bool {
	switch name {
	case "LOAD_FILE", "OUTFILE", "DUMPFILE", "SLEEP", "BENCHMARK", "SYS_EXEC", "SYS_EVAL",
		"GET_LOCK", "RELEASE_LOCK", "RELEASE_ALL_LOCKS",
		"MASTER_POS_WAIT", "SOURCE_POS_WAIT", "WAIT_FOR_EXECUTED_GTID_SET", "WAIT_UNTIL_SQL_THREAD_AFTER_GTIDS":
		return true
	}
	return hasAnyPrefix(name, "SYS_")
}

func hasAnyPrefix(name string, prefixes ...string) bool {
	for _, p := range prefixes {
		if strings.HasPrefix(name, p) {
			return true
		}
	}
	return false
}

// kwLoad starts MySQL's LOAD DATA.
const kwLoad = "LOAD"

// maxDeniedNameBytes bounds the name Denied reports.
const maxDeniedNameBytes = 64

// Denied returns the first name in sql, as it is written, that the agent path
// never allows (empty when there is none). The text may hold several
// statements; all are read.
func Denied(sql string, d Dialect) string {
	denied := deniedPG
	if d == MySQL {
		denied = deniedMy
	}
	for _, raw := range scan(sql, d) {
		for i := range raw.toks {
			name, ok := nameAt(raw.toks, i, sql)
			if !ok {
				continue
			}
			if denied(name) || (d == MySQL && isLoadData(raw.toks, i, name)) {
				return reportable(name)
			}
		}
	}
	return ""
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
