package database

// Statements and names the tests repeat.
const (
	sqlSelect1   = "SELECT 1"
	sqlSelectN   = "SELECT n"
	sqlSelectT   = "SELECT t"
	colNote      = "note"
	sqlTwo       = "SELECT 1; SELECT 2"
	sqlBegin     = "BEGIN"
	sqlStartTx   = "START TRANSACTION"
	sqlCommit    = "COMMIT"
	sqlRollback  = "ROLLBACK"
	textNaN      = "NaN"
	schemaPublic = "public"
	keepText     = "keep"
)

// retentionTimers is the timers a service keeps pending on its own: the daily
// history retention. A test that waits for a timer of its own waits for these too.
const retentionTimers = 1
