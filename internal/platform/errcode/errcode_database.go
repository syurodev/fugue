package errcode

func databaseRegistry() []Entry {
	return []Entry{
		{DatabaseNotFound, true, "the database connection does not exist in the caller's scope"},
		{DatabaseNameTaken, true, "another database connection in the same scope already uses this name"},
		{DatabaseInvalidConnection, true, "a database connection value is invalid, for example a missing environment label or an SSH configuration of another scope"},
		{DatabaseInvalidURL, true, "the connection URL is not valid; the message never repeats the URL"},
		{DatabaseFileInvalid, true, "a certificate or key file is missing, is not a regular file of at most 1 MiB or cannot be read"},
		{DatabasePasswordRequired, true, "the connection uses a password and none is stored or provided"},
		{DatabaseAuthFailed, true, "the database server refused the user or the authentication method"},
		{DatabaseDBNotFound, true, "the database server has no database of that name"},
		{DatabaseTLSFailed, true, "the TLS handshake with the database server failed or its certificate was refused"},
		{DatabaseTimeout, true, "the database server did not answer in time"},
		{DatabaseTunnelFailed, true, "the SSH tunnel to the database could not be opened"},
		{DatabaseUnreachable, true, "the database server could not be reached"},
		{DatabaseQueryFailed, true, "a statement failed on the server; the server's cleaned text and SQLSTATE travel in the statement result, never in the error"},
		{DatabaseWarningRequired, true, "a write or DDL on a prod-labelled connection needs acknowledged_warning = true while the connection's warning is on"},
		{DatabaseSessionNotFound, true, "the query session does not exist, was closed or idled out, or belongs to another workspace"},
		{DatabaseSessionBusy, true, "the session is running a statement; one runs at a time"},
		{DatabaseSessionLimit, true, "the connection already has 16 open sessions"},
		{DatabaseCursorExpired, true, "the result cursor or the cell is no longer available: it idled out for 5 minutes, a newer run replaced it, or the cell was not kept"},
		{DatabaseSQLTooLarge, true, "the SQL is larger than 1 MiB or holds more than 1000 statements"},
		{DatabaseExportPathInvalid, true, "the export path is not an absolute path to a regular file in a directory, or it resolves to a directory, a device or a symlink pointing outside its directory"},
		{DatabaseExportExists, true, "the export file exists and overwrite was not confirmed"},
		{DatabaseExportInvalid, true, "an export needs exactly one read statement and, for SQL INSERT, a table name"},
		{DatabaseInvalidFilter, true, "a table filter must be one condition; a second statement is refused"},
		{DatabaseExportTooLarge, true, "the export reached the 4 GiB file limit and was removed"},
		{DatabaseExportGrantInvalid, true, "the export grant token is missing, unknown, already used, expired, or belongs to another session or connection"},
		{DatabaseAgentRefused, true, "an agent database tool refused the call before it reached the server: the statement is not one the tool allows, the connection is not visible or its label forbids writes, or the session's SQL rules cannot be trusted"},
		{DatabaseAgentRateLimited, true, "an agent session made more than 30 fugue_db_* calls in a minute"},
		{DatabaseAgentDenied, true, "the user denied the write the agent asked for, or the approval could not be used for it"},
	}
}
