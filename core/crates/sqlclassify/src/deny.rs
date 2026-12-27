//! Purpose: the names the agent path never allows, whatever the statement's kind: "read" only
//! means "no write keyword", and a SELECT can still read a server file, take a lock, sleep or
//! run another statement.
//! Owner: Database module (FUG-672).
//! Callers: the agent database tools.
//!
//! The check reads the token stream, so a name inside a string or a comment never counts, while
//! a quoted identifier is compared after unquoting, in upper case. It is deliberately blunt: a
//! column that happens to carry such a name is refused too (fail closed).

use crate::lex::{Token, TokenKind};
use crate::name::{after_uescape, quoted_name, unreadable_uescape};
use crate::reading::readings;
use crate::Dialect;

/// The longest name [`denied`] reports.
const MAX_NAME_BYTES: usize = 64;

/// PostgreSQL names denied wherever they appear: functions that read the server's files, run
/// SQL text or move large objects, and the catalogs that hold credentials, the server's files or
/// real sample values.
const PG_DENIED: &[&str] = &[
    "LOREAD",
    "LOWRITE",
    "COPY",
    "SET_CONFIG",
    "CURRENT_SETTING",
    "TS_STAT",
    "TS_REWRITE",
    "CONNECTBY",
    "XPATH_TABLE",
    "PG_AUTHID",
    "PG_SHADOW",
    "PG_SETTINGS",
    "PG_STATS",
    "PG_STATS_EXT",
    "PG_STATS_EXT_EXPRS",
    "PG_STATISTIC",
    "PG_STATISTIC_EXT",
    "PG_STATISTIC_EXT_DATA",
    "GIN_CLEAN_PENDING_LIST",
    "PG_USER_MAPPING",
    "PG_USER_MAPPINGS",
    // The same options, as `information_schema` shows them.
    "USER_MAPPING_OPTIONS",
    "_PG_USER_MAPPINGS",
    "PG_SUBSCRIPTION",
    "PG_FILE_SETTINGS",
    "PG_HBA_FILE_RULES",
    "PG_IDENT_FILE_MAPPINGS",
];
const PG_DENIED_PREFIXES: &[&str] = &[
    "DBLINK",
    "QUERY_TO_XML",
    "TABLE_TO_XML",
    "CURSOR_TO_XML",
    "SCHEMA_TO_XML",
    "DATABASE_TO_XML",
    "CROSSTAB",
    "LO_",
    "BRIN_",
    "PG_SLEEP",
    "PG_ADVISORY_",
    "PG_TRY_ADVISORY_",
    "PG_LS_",
    "PG_READ_",
    "PG_STAT_FILE",
    "PG_LOGDIR_LS",
    "PG_REPLICATION_",
    "PG_LOGICAL_",
    "PG_TERMINATE_",
    "PG_CANCEL_",
];
/// The reviewed `pg_*` functions an agent may call: each only reads the catalog or computes on
/// its argument. Any other `pg_*` name that is called is denied.
const PG_SAFE_FUNCTIONS: &[&str] = &[
    // the type of a value
    "PG_TYPEOF",
    "PG_BASETYPE",
    // formatting, value and catalog sizes
    "PG_SIZE_PRETTY",
    "PG_SIZE_BYTES",
    "PG_COLUMN_SIZE",
    "PG_COLUMN_COMPRESSION",
    "PG_RELATION_SIZE",
    "PG_TOTAL_RELATION_SIZE",
    "PG_TABLE_SIZE",
    "PG_INDEXES_SIZE",
    "PG_DATABASE_SIZE",
    // definitions from the catalog
    "PG_GET_VIEWDEF",
    "PG_GET_INDEXDEF",
    "PG_GET_CONSTRAINTDEF",
    "PG_GET_FUNCTIONDEF",
    "PG_GET_TRIGGERDEF",
    "PG_GET_RULEDEF",
    "PG_GET_STATISTICSOBJDEF",
    "PG_GET_EXPR",
    "PG_GET_USERBYID",
    "PG_GET_SERIAL_SEQUENCE",
    "PG_GET_FUNCTION_ARGUMENTS",
    "PG_GET_FUNCTION_IDENTITY_ARGUMENTS",
    "PG_GET_FUNCTION_RESULT",
    // encoding names and session facts
    "PG_ENCODING_TO_CHAR",
    "PG_CHAR_TO_ENCODING",
    "PG_IS_IN_RECOVERY",
    "PG_POSTMASTER_START_TIME",
    "PG_BACKEND_PID",
    "PG_CONF_LOAD_TIME",
    "PG_TRIGGER_DEPTH",
    "PG_MY_TEMP_SCHEMA",
    "PG_HAS_ROLE",
    // search path visibility and names of catalog objects
    "PG_TABLE_IS_VISIBLE",
    "PG_TYPE_IS_VISIBLE",
    "PG_FUNCTION_IS_VISIBLE",
    "PG_OPERATOR_IS_VISIBLE",
    "PG_OPCLASS_IS_VISIBLE",
    "PG_COLLATION_IS_VISIBLE",
    "PG_CONVERSION_IS_VISIBLE",
    "PG_DESCRIBE_OBJECT",
    "PG_IDENTIFY_OBJECT",
    "PG_RELATION_IS_UPDATABLE",
    "PG_COLUMN_IS_UPDATABLE",
    // parse a value, run nothing
    "PG_INPUT_IS_VALID",
    "PG_INPUT_ERROR_INFO",
];
/// MySQL names denied wherever they appear: functions that read files, block, take locks or run
/// server code, the credential tables and the stored histograms.
const MY_DENIED: &[&str] = &[
    "LOAD_FILE",
    "OUTFILE",
    "DUMPFILE",
    "SLEEP",
    "BENCHMARK",
    "SYS_EXEC",
    "SYS_EVAL",
    "GET_LOCK",
    "RELEASE_LOCK",
    "RELEASE_ALL_LOCKS",
    "MASTER_POS_WAIT",
    "MASTER_GTID_WAIT",
    "SOURCE_POS_WAIT",
    "WAIT_FOR_EXECUTED_GTID_SET",
    "WAIT_UNTIL_SQL_THREAD_AFTER_GTIDS",
    "GLOBAL_PRIV",
    "PASSWORD_HISTORY",
    "SLAVE_MASTER_INFO",
    "REPLICA_MASTER_INFO",
    "SLAVE_RELAY_LOG_INFO",
    "COLUMN_STATISTICS",
    "COLUMN_STATS",
    "TABLE_STATS",
    "INDEX_STATS",
];
const MY_DENIED_PREFIXES: &[&str] = &["SYS_", "SERVICE_GET_"];
/// PostgreSQL settings that name a server file, directory or TLS key.
const PG_SECRET_SETTINGS: &[&str] = &["DATA_DIRECTORY", "SSL_", "LOG_DIRECTORY", "CONFIG_FILE", "HBA_FILE", "IDENT_FILE"];

/// The first name in `sql` that the agent path never allows, reduced to letters, digits and
/// `_`, or `UNSCANNED` for a text with more statements than are read. The text may hold several statements; all are read, in every way the server could be
/// set to read them, the default first: a name one reading sees is enough.
pub fn denied(sql: &str, dialect: Dialect) -> Option<String> {
    let src = sql.as_bytes();
    for raw in readings(src, dialect).flatten() {
        // A name cannot be ruled out in what was not read.
        if raw.unscanned {
            return Some("UNSCANNED".to_owned());
        }
        let names = Names { src, toks: &raw.toks };
        for i in 0..raw.toks.len() {
            let Some(name) = names.at(i) else { continue };
            let hit = match dialect {
                Dialect::MySql => names.denied_mysql(i, &name),
                // A name whose escape character cannot be told may be any name.
                Dialect::Postgres => names.denied_pg(i, &name) || unreadable_uescape(src, &raw.toks, i),
            };
            if hit {
                return Some(reportable(&name));
            }
        }
    }
    None
}

/// A denied name kept short and plain, so the refusal cannot carry anything but a name.
fn reportable(name: &str) -> String {
    name.chars().filter(|&c| c == '_' || c.is_ascii_uppercase() || c.is_ascii_digit()).take(MAX_NAME_BYTES).collect()
}

fn has_prefix(name: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| name.starts_with(p))
}

fn mysql_name(name: &str) -> bool {
    MY_DENIED.contains(&name) || has_prefix(name, MY_DENIED_PREFIXES) || (!name.is_ascii() && folds_to_denied(name))
}

/// MariaDB and MySQL 5.7 may match a function's name by their collation, which takes `ſ` for `s`
/// and `í` for `i`: a character that is not ASCII stands for any letter, as long as one ASCII
/// letter of the name is that of the denied one.
fn folds_to_denied(name: &str) -> bool {
    let chars: Vec<char> = name.chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect();
    let like = |denied: &str, whole: bool| {
        let fits = if whole { chars.len() == denied.len() } else { chars.len() >= denied.len() };
        let pairs = || chars.iter().zip(denied.chars());
        fits && pairs().all(|(&c, d)| c == d || !c.is_ascii()) && pairs().any(|(&c, d)| c == d && c.is_ascii_alphabetic())
    };
    MY_DENIED.iter().any(|d| like(d, true)) || MY_DENIED_PREFIXES.iter().any(|p| like(p, false))
}

#[derive(Clone, Copy)]
struct Names<'a> {
    src: &'a [u8],
    toks: &'a [Token],
}

impl Names<'_> {
    /// The upper-case name of the word, or of the quoted identifier, at `i`.
    fn at(self, i: usize) -> Option<String> {
        let t = self.toks.get(i)?;
        match t.kind {
            TokenKind::Word => Some(String::from_utf8_lossy(&t.text(self.src).to_ascii_uppercase()).into_owned()),
            TokenKind::Other => quoted_name(self.src, self.toks, i),
            _ => None,
        }
    }

    fn denied_pg(self, i: usize, name: &str) -> bool {
        if PG_DENIED.contains(&name) || has_prefix(name, PG_DENIED_PREFIXES) || self.shows_secret_setting(i, name) {
            return true;
        }
        // A `UESCAPE` clause stands between a `U&"..."` name and its parenthesis.
        let called = self.toks.get(after_uescape(self.src, self.toks, i + 1)).is_some_and(|t| t.kind == TokenKind::Open);
        name.starts_with("PG_") && called && !PG_SAFE_FUNCTIONS.contains(&name)
    }

    fn denied_mysql(self, i: usize, name: &str) -> bool {
        mysql_name(name) || self.is_load_data(i) || self.is_credential_ref(i, name)
    }

    /// LOAD DATA reads a server file into a table.
    fn is_load_data(self, i: usize) -> bool {
        self.toks.get(i).is_some_and(|t| t.is_word(self.src, "LOAD")) && self.toks.get(i + 1).is_some_and(|t| t.is_word(self.src, "DATA"))
    }

    /// `mysql.user` and the like, and SHOW GRANTS and SHOW CREATE USER, which print the
    /// account's password hash and privileges.
    fn is_credential_ref(self, i: usize, name: &str) -> bool {
        if name == "MYSQL" && i + 2 < self.toks.len() && self.toks.get(i + 1).is_some_and(|t| t.is_punct(self.src, b'.')) {
            return self.at(i + 2).is_some_and(|next| next == "USER" || next == "SERVERS" || mysql_name(&next));
        }
        if i != 0 || name != "SHOW" {
            return false;
        }
        let mut words = (1..self.toks.len()).filter_map(|j| self.at(j));
        match words.next().as_deref() {
            Some("GRANTS") => true,
            Some("CREATE") => words.next().as_deref() == Some("USER"),
            _ => false,
        }
    }

    /// SHOW ALL, and SHOW of a setting that `current_setting` would be refused for.
    fn shows_secret_setting(self, i: usize, name: &str) -> bool {
        // Not only the second token: a `U&"..."` name is the fourth.
        i > 0
            && self.toks.first().is_some_and(|t| t.is_word(self.src, "SHOW"))
            && (name == "ALL" || has_prefix(name, PG_SECRET_SETTINGS) || name.ends_with("_FILE"))
    }
}
