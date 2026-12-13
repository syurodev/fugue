package classify

import "strings"

// deniedPG reports whether a PostgreSQL name is denied wherever it appears: the
// functions that read the server's files, run SQL text or move large objects, the
// catalogs that hold credentials, and the families of such functions.
func deniedPG(name string) bool {
	switch name {
	case "LOREAD", "LOWRITE", kwCopy, "SET_CONFIG", "CURRENT_SETTING",
		// Functions that run the SQL text they are given, so a denied function
		// inside the text would run.
		"TS_STAT", "TS_REWRITE", "CONNECTBY", "XPATH_TABLE",
		// Catalogs that hold credentials or the server's files.
		"PG_AUTHID", "PG_SHADOW", "PG_SETTINGS",
		// Statistics catalogs hold real sample values of every column.
		"PG_STATS", "PG_STATS_EXT", "PG_STATS_EXT_EXPRS", "PG_STATISTIC", "PG_STATISTIC_EXT", "PG_STATISTIC_EXT_DATA", "GIN_CLEAN_PENDING_LIST", "PG_USER_MAPPING", "PG_USER_MAPPINGS", "PG_SUBSCRIPTION",
		"PG_FILE_SETTINGS", "PG_HBA_FILE_RULES", "PG_IDENT_FILE_MAPPINGS":
		return true
	}
	return hasAnyPrefix(name, "DBLINK", "QUERY_TO_XML", "TABLE_TO_XML", "CURSOR_TO_XML", "SCHEMA_TO_XML", "DATABASE_TO_XML", "CROSSTAB",
		"LO_", "BRIN_", "PG_SLEEP", "PG_ADVISORY_", "PG_TRY_ADVISORY_", "PG_LS_", "PG_READ_", "PG_STAT_FILE", "PG_LOGDIR_LS",
		"PG_REPLICATION_", "PG_LOGICAL_", "PG_TERMINATE_", "PG_CANCEL_")
}

// pgSafeFunc is the reviewed list of pg_* functions an agent may call. Each only
// reads the catalog or computes on its argument: it signals no backend, touches
// no file, takes no lock and changes no server state.
func pgSafeFunc(name string) bool {
	switch name {
	case "PG_TYPEOF", "PG_BASETYPE", // the type of a value
		"PG_SIZE_PRETTY", "PG_SIZE_BYTES", "PG_COLUMN_SIZE", "PG_COLUMN_COMPRESSION", // formatting and value sizes
		"PG_RELATION_SIZE", "PG_TOTAL_RELATION_SIZE", "PG_TABLE_SIZE", "PG_INDEXES_SIZE", "PG_DATABASE_SIZE", // catalog sizes
		"PG_GET_VIEWDEF", "PG_GET_INDEXDEF", "PG_GET_CONSTRAINTDEF", "PG_GET_FUNCTIONDEF", "PG_GET_TRIGGERDEF", "PG_GET_RULEDEF",
		"PG_GET_STATISTICSOBJDEF", "PG_GET_EXPR", "PG_GET_USERBYID", "PG_GET_SERIAL_SEQUENCE", // definitions from the catalog
		"PG_GET_FUNCTION_ARGUMENTS", "PG_GET_FUNCTION_IDENTITY_ARGUMENTS", "PG_GET_FUNCTION_RESULT",
		"PG_ENCODING_TO_CHAR", "PG_CHAR_TO_ENCODING", // encoding names
		"PG_IS_IN_RECOVERY", "PG_POSTMASTER_START_TIME", "PG_BACKEND_PID", "PG_CONF_LOAD_TIME", "PG_TRIGGER_DEPTH", "PG_MY_TEMP_SCHEMA", // session facts
		"PG_HAS_ROLE",                                                                                                                                                                   // a yes or no about the caller's own roles
		"PG_TABLE_IS_VISIBLE", "PG_TYPE_IS_VISIBLE", "PG_FUNCTION_IS_VISIBLE", "PG_OPERATOR_IS_VISIBLE", "PG_OPCLASS_IS_VISIBLE", "PG_COLLATION_IS_VISIBLE", "PG_CONVERSION_IS_VISIBLE", // search path visibility
		"PG_DESCRIBE_OBJECT", "PG_IDENTIFY_OBJECT", "PG_RELATION_IS_UPDATABLE", "PG_COLUMN_IS_UPDATABLE", // names of catalog objects
		"PG_INPUT_IS_VALID", "PG_INPUT_ERROR_INFO": // parse a value, run nothing
		return true
	}
	return false
}

// deniedMy reports whether a MySQL name is denied: the functions that read files,
// block, take locks or run server code, and the credential tables.
func deniedMy(name string) bool {
	switch name {
	case "LOAD_FILE", "OUTFILE", "DUMPFILE", "SLEEP", "BENCHMARK", "SYS_EXEC", "SYS_EVAL",
		"GET_LOCK", "RELEASE_LOCK", "RELEASE_ALL_LOCKS",
		"MASTER_POS_WAIT", "MASTER_GTID_WAIT", "SOURCE_POS_WAIT", "WAIT_FOR_EXECUTED_GTID_SET", "WAIT_UNTIL_SQL_THREAD_AFTER_GTIDS",
		"GLOBAL_PRIV", "PASSWORD_HISTORY", "SLAVE_MASTER_INFO", "REPLICA_MASTER_INFO", "SLAVE_RELAY_LOG_INFO",
		// Stored histograms hold real sample values.
		"COLUMN_STATISTICS", "COLUMN_STATS", "TABLE_STATS", "INDEX_STATS":
		return true
	}
	return hasAnyPrefix(name, "SYS_", "SERVICE_GET_")
}

// isMySQLCredentialRef: mysql.user, and SHOW CREATE USER and SHOW GRANTS, which
// print the account's password hash and privileges.
func isMySQLCredentialRef(toks []token, i int, name, sql string) bool {
	if name == "MYSQL" && i+2 < len(toks) && isDot(toks, i+1, sql) {
		next, ok := nameAt(toks, i+2, sql)
		return ok && (next == "USER" || next == "SERVERS" || deniedMy(next))
	}
	return i == 0 && name == kwShow && isShowCredentials(toks, sql)
}

// isShowCredentials: the SHOW at toks[0] is SHOW GRANTS or SHOW CREATE USER.
func isShowCredentials(toks []token, sql string) bool {
	words := make([]string, 0, 3)
	for i := 1; i < len(toks) && len(words) < 2; i++ {
		if name, ok := nameAt(toks, i, sql); ok {
			words = append(words, name)
		}
	}
	return len(words) > 0 && (words[0] == "GRANTS" || (len(words) > 1 && words[0] == kwCreate && words[1] == "USER"))
}

const kwCreate = "CREATE"

func isDot(toks []token, i int, sql string) bool {
	return toks[i].kind == tokOther && sql[toks[i].from:toks[i].to] == "."
}

// isShowSecretSetting: on PostgreSQL SHOW ALL, and SHOW of a setting that names a
// server file or directory or a TLS key, say what current_setting would, so they
// follow its rule.
func isShowSecretSetting(toks []token, i int, name string) bool {
	if i != 1 || len(toks) < 2 || toks[0].kind != tokWord || toks[0].text != "SHOW" {
		return false
	}
	return name == "ALL" || hasAnyPrefix(name, "DATA_DIRECTORY", "SSL_", "LOG_DIRECTORY", "CONFIG_FILE", "HBA_FILE", "IDENT_FILE") || strings.HasSuffix(name, "_FILE")
}

func hasAnyPrefix(name string, prefixes ...string) bool {
	for _, p := range prefixes {
		if strings.HasPrefix(name, p) {
			return true
		}
	}
	return false
}
