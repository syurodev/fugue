// Package classify splits SQL text into statements and sorts each one into
// read, write, ddl or unknown (database.mdx DB-21). It has its own tokenizer:
// comments (including PostgreSQL's nested ones and MySQL's # and executable
// comments), quoted strings and identifiers and PostgreSQL dollar quoting are
// recognised, so a semicolon or a keyword inside them never counts.
//
// For the user it only drives warnings. For the agent path (D3) the result is a
// hard limit, so the rules fail closed: anything the tokenizer cannot prove is
// unknown, and unknown counts as a write. The text is lexed once for every way
// the server may read its quotes (backslash escapes on or off, double quotes as
// strings or identifiers); if the readings disagree the statements are unknown.
//
// Read means only "no write keyword": a SELECT may still call a function with
// side effects or read a server file. The agent path must also apply the
// function denylist of database.mdx §9 and run in a READ ONLY transaction.
//
// Owner: Database module (FUG-289). Allowed callers: internal/database and the
// agent policy built on it. It imports nothing from the module.
package classify
