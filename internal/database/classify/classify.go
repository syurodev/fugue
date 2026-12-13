package classify

import "slices"

// Dialect selects the lexical rules of an engine.
type Dialect uint8

// The dialects.
const (
	Postgres Dialect = iota
	MySQL
)

// Kind is what a statement does.
type Kind string

// The kinds. Unknown is anything that is not provably one of the others and is
// treated as a write.
const (
	Read    Kind = "read"
	Write   Kind = "write"
	DDL     Kind = "ddl"
	Unknown Kind = "unknown"
)

// Keywords the rules name more than once.
const (
	kwSelect  = "SELECT"
	kwValues  = "VALUES"
	kwTable   = "TABLE"
	kwInsert  = "INSERT"
	kwUpdate  = "UPDATE"
	kwDelete  = "DELETE"
	kwMerge   = "MERGE"
	kwReplace = "REPLACE"
	kwAlter   = "ALTER"
	kwCopy    = "COPY"
	kwShow    = "SHOW"
)

// Warning is a non-blocking remark about a statement.
type Warning string

// WarnNoWhere marks an UPDATE or DELETE with no WHERE clause.
const WarnNoWhere Warning = "no_where"

// Statement is one statement of the input.
type Statement struct {
	// Text is the statement without its terminating semicolon, comments
	// included, so it runs as typed.
	Text string
	// Start and End are byte offsets of Text in the input.
	Start, End int
	Kind       Kind
	// Verb is the first keyword in upper case, empty when there is none.
	Verb     string
	Warnings []Warning
	// Parenthesized: the first token is an opening parenthesis, as in
	// (ANALYZE) or (SELECT 1) UNION .... The agent's EXPLAIN refuses it.
	Parenthesized bool
	// session: the statement is provably session-scoped (see sessionScoped).
	session bool
}

// sessionScoped says a statement provably changes only the session or the
// transaction of its own connection, so the user's prod warning does not apply:
// BEGIN, END, SAVEPOINT, RELEASE, USE, START TRANSACTION, COMMIT and ROLLBACK
// (not of a prepared transaction), PostgreSQL SET and RESET, and MySQL SET unless
// it reaches beyond the session or changes how the server reads the next
// statement: SET NAMES, SET CHARACTER SET, SET CHARSET, character_set_client and
// sql_mode (also as @@ variables or in a list), any SET that holds a quoted token, and MariaDB's
// SET STATEMENT ... FOR, which runs a statement. Those are not exempt: the
// caller must read the session's state again before it trusts a later
// classification (FUG-310). MySQL RESET and START REPLICA are never exempt.
func sessionScoped(verb string, toks []token, d Dialect) bool {
	switch verb {
	case "BEGIN", "END", "SAVEPOINT", "RELEASE", "USE":
		return true
	case "START":
		return len(toks) > 1 && toks[1].text == "TRANSACTION"
	case "COMMIT", "ROLLBACK":
		return !hasWord(toks, "PREPARED")
	case "RESET":
		return d == Postgres
	case "SET":
		return d == Postgres || (!hasWord(toks, mysqlSetEscapes()...) && !hasQuoted(toks))
	}
	return false
}

// mysqlSetEscapes are the words that take a MySQL SET beyond the plain session
// settings.
func mysqlSetEscapes() []string {
	return []string{
		"GLOBAL", "PERSIST", "PERSIST_ONLY", "PASSWORD", "DEFAULT", "RESOURCE",
		"NAMES", "CHARACTER", "CHARSET", "CHARACTER_SET_CLIENT", "SQL_MODE", "STATEMENT",
	}
}

// hasQuoted: a quoted token (a string, or a name in back quotes) hides which
// variable a SET assigns; with ANSI_QUOTES a "name" is an identifier too, and the
// lexer reads it as a string.
func hasQuoted(toks []token) bool {
	return slices.ContainsFunc(toks, func(t token) bool {
		return t.kind == tokString || (t.kind == tokOther && t.text == backQuoted)
	})
}

func hasWord(toks []token, words ...string) bool {
	for _, t := range toks {
		if t.kind == tokWord && slices.Contains(words, t.text) {
			return true
		}
	}
	return false
}

// Distrust turns the statement into an unknown one. The caller does it when the
// session's character set or string rules are not the ones the lexer assumes
// (UTF-8, standard_conforming_strings on), so what the lexer saw as quoted or as
// a comment may be code to the server, and nothing about the statement is proven.
func (s *Statement) Distrust() {
	s.Kind, s.session = Unknown, false
}

// AltersSession reports whether the statement may change how the server reads
// the statements that follow it: it is unknown and not provably session-scoped
// (SET NAMES, EXECUTE, CALL, DO ...). The caller reads the session's state again
// after it runs.
func (s *Statement) AltersSession() bool {
	return s.Kind == Unknown && !s.session
}

// Mutating reports whether the user's prod warning applies: write, ddl and
// unknown statements, except those that are provably session-scoped. Hard limits
// (the agent path) use Kind, never this.
func (s *Statement) Mutating() bool {
	return s.Kind != Read && !s.session
}

func isReadVerb(v string) bool {
	switch v {
	case kwValues, kwTable, kwShow, "DESCRIBE", "DESC":
		return true
	}
	return false
}

func isWriteVerb(v string) bool {
	switch v {
	case kwInsert, kwUpdate, kwDelete, kwMerge, kwReplace, "UPSERT", kwCopy, "LOAD", "IMPORT":
		return true
	}
	return false
}

func isDDLVerb(v string) bool {
	switch v {
	case "CREATE", kwAlter, "DROP", "TRUNCATE", "RENAME", "COMMENT", "GRANT", "REVOKE", "REINDEX",
		"VACUUM", "CLUSTER", "ANALYZE", "ANALYSE", "REFRESH", "OPTIMIZE", "REPAIR":
		return true
	}
	return false
}

// isDML: a CTE with one of these changes data.
func isDML(w string) bool {
	switch w {
	case kwInsert, kwUpdate, kwDelete, kwMerge, kwReplace:
		return true
	}
	return false
}

// isExplainable: the words that start a statement EXPLAIN may be given.
func isExplainable(w string) bool {
	switch w {
	case kwSelect, "WITH", kwInsert, kwUpdate, kwDelete, kwMerge, kwReplace, kwValues, kwTable,
		"CREATE", kwAlter, "DROP", "TRUNCATE", "CALL", "DO", "EXECUTE", "DECLARE", "REFRESH", kwCopy, "LOAD":
		return true
	}
	return false
}

// isLockClause: the word after FOR that takes row locks.
func isLockClause(w string) bool {
	switch w {
	case kwUpdate, "SHARE", "NO", "KEY":
		return true
	}
	return false
}

// Split splits sql at top-level semicolons and classifies every statement.
// Text that holds only whitespace and comments yields no statement.
func Split(sql string, d Dialect) []Statement {
	var out []Statement
	for _, raw := range scan(sql, d) {
		if len(raw.toks) == 0 && !raw.exec {
			continue
		}
		kind, verb := classifyTokens(raw.toks, d)
		if raw.exec || raw.bad {
			// Nothing about it is proven, not even its verb.
			kind, verb = Unknown, ""
		}
		st := Statement{
			Text: sql[raw.start:raw.end], Start: raw.start, End: raw.end, Kind: kind, Verb: verb,
			Parenthesized: len(raw.toks) > 0 && raw.toks[0].kind == tokOpen,
		}
		if verb != "" {
			toks := wordsFrom(raw.toks)
			st.Warnings = warnings(toks)
			st.session = sessionScoped(verb, toks, d)
		}
		out = append(out, st)
	}
	return out
}

// Classify returns the kind of a text that must hold exactly one statement; it
// is unknown when it holds none or several.
func Classify(sql string, d Dialect) Kind {
	stmts := Split(sql, d)
	if len(stmts) != 1 {
		return Unknown
	}
	return stmts[0].Kind
}

func classifyTokens(toks []token, d Dialect) (Kind, string) {
	i := 0
	for i < len(toks) && toks[i].kind == tokOpen {
		i++
	}
	if i >= len(toks) || toks[i].kind != tokWord {
		return Unknown, ""
	}
	toks = toks[i:]
	verb := toks[0].text
	return kindOf(verb, toks, d), verb
}

func kindOf(verb string, toks []token, d Dialect) Kind {
	switch {
	case verb == kwSelect || verb == kwValues || verb == kwTable:
		// INTO and the locking clauses apply to TABLE and VALUES too.
		return selectKind(toks)
	case verb == "WITH":
		return withKind(toks)
	case verb == "EXPLAIN":
		return explainKind(toks, d)
	case verb == "DESCRIBE" || verb == "DESC":
		return describeKind(toks, d)
	case isReadVerb(verb):
		return Read
	case isWriteVerb(verb):
		return Write
	case isDDLVerb(verb):
		return DDL
	}
	return Unknown
}

// selectKind: SELECT ... INTO creates a table (or writes a file or variable),
// and a locking clause takes row locks, so both are writes.
func selectKind(toks []token) Kind {
	for i, t := range toks {
		if t.kind != tokWord {
			continue
		}
		switch {
		case t.text == "INTO":
			return Write
		case t.text == "FOR" && i+1 < len(toks) && toks[i+1].kind == tokWord && isLockClause(toks[i+1].text):
			return Write
		case t.text == "LOCK" && i+2 < len(toks) && toks[i+1].text == "IN" && toks[i+2].text == "SHARE":
			return Write
		}
	}
	return Read
}

// withKind: a CTE may hold a data-modifying statement, at any depth.
func withKind(toks []token) Kind {
	hasSelect := false
	for _, t := range toks {
		if t.kind != tokWord {
			continue
		}
		if isDML(t.text) {
			return Write
		}
		hasSelect = hasSelect || t.text == kwSelect || t.text == kwValues || t.text == kwTable
	}
	if !hasSelect {
		return Unknown
	}
	return selectKind(toks)
}

// explainKind: EXPLAIN ANALYZE runs the statement, so whatever follows decides,
// and an explained statement that is not a read counts as a write.
func explainKind(toks []token, d Dialect) Kind {
	i := 1
	if i < len(toks) && toks[i].kind == tokOpen {
		i = skipGroup(toks, i)
	}
	for ; i < len(toks); i++ {
		if toks[i].kind != tokWord || toks[i].depth != 0 || !isExplainable(toks[i].text) {
			continue
		}
		if inner := kindOf(toks[i].text, toks[i:], d); inner == Read || inner == Unknown {
			return inner
		}
		return Write
	}
	if d == MySQL {
		return Read // EXPLAIN <table> describes it
	}
	return Unknown
}

// describeKind: MySQL's DESC and DESCRIBE are EXPLAIN. With a statement, ANALYZE or
// FORMAT after them they plan or run it, so what follows decides, as it does for
// EXPLAIN, and a plan is never a plain read. DESC <table> describes the table.
func describeKind(toks []token, d Dialect) Kind {
	if len(toks) > 1 && toks[1].kind == tokWord && (isExplainable(toks[1].text) || toks[1].text == "ANALYZE" || toks[1].text == "ANALYSE" || toks[1].text == "FORMAT") {
		if k := explainKind(toks, d); k != Read {
			return k
		}
		return Unknown
	}
	return explainKind(toks, d)
}

func skipGroup(toks []token, i int) int {
	depth := 0
	for ; i < len(toks); i++ {
		if toks[i].kind == tokOpen {
			depth++
		}
		if toks[i].kind == tokClose {
			depth--
			if depth == 0 {
				return i + 1
			}
		}
	}
	return i
}

// wordsFrom drops the leading parentheses: the tokens from the first word.
func wordsFrom(toks []token) []token {
	for i, t := range toks {
		if t.kind != tokOpen {
			return toks[i:]
		}
	}
	return nil
}

// warnings returns the remarks about a statement: an UPDATE or DELETE that is the
// statement itself (or follows the CTEs of a WITH), with no WHERE of its own. A
// FOR UPDATE, ON DUPLICATE KEY UPDATE or a subquery's WHERE does not count.
func warnings(toks []token) []Warning {
	for i, t := range toks {
		if t.kind != tokWord || t.depth != 0 || (t.text != kwUpdate && t.text != kwDelete) {
			continue
		}
		if i != 0 && toks[i-1].kind != tokClose {
			continue
		}
		for _, u := range toks[i+1:] {
			if u.kind == tokWord && u.depth == 0 && u.text == "WHERE" {
				return nil
			}
		}
		return []Warning{WarnNoWhere}
	}
	return nil
}
