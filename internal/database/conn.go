package database

import (
	"context"

	"github.com/syurodev/fugue/internal/database/classify"
)

// Conn is one dedicated database connection, the one a session owns (DB-11).
// Nothing in it is shared with the pool: SET, temp tables and transactions stay
// on it until Discard.
type Conn interface {
	// Query starts one statement. The context bounds the statement and, for a
	// RowSet still being read, the reading too.
	Query(ctx context.Context, sql string) (RowSet, error)
	// Cancel asks the server to stop the statement now running, from another
	// goroutine. cancel ends the context the statement runs under; an engine
	// that can stop the statement on the server leaves it alone, so the
	// connection stays usable.
	Cancel(ctx context.Context, cancel context.CancelFunc)
	// AbortsTxOnCancel says canceling a statement aborts the transaction it runs
	// in (PostgreSQL); MySQL's KILL QUERY does not.
	AbortsTxOnCancel() bool
	// TxState reports the transaction state after the last statement.
	TxState() TxState
	// Trusted says the session reads SQL the way the classifier assumes (UTF-8;
	// PostgreSQL also standard_conforming_strings on), so a classification may be
	// believed. It is cheap and never does I/O; call it only while holding the
	// session's run slot. Use session.trusted, which also refreshes a stale view.
	Trusted() bool
	// Refresh reads the session's state from the server again, for an engine whose
	// state is not pushed (MySQL). No statement may be running on the connection.
	Refresh(ctx context.Context) error
	// Discard closes the connection and everything it holds, rolling back an
	// open transaction. ctx only carries values: the close has its own deadline.
	Discard(ctx context.Context)
}

// TxState is the transaction state of a connection.
type TxState struct {
	// Open: a transaction is open. Failed: it is open and aborted, so only a
	// rollback is accepted (PostgreSQL).
	Open, Failed bool
}

// RowSet is the result of one statement, read row by row.
type RowSet interface {
	Columns() []ResultColumn
	// Next advances to the next row and reports whether there is one.
	Next() bool
	// Scan returns the current row.
	Scan(m ScanMode) ([]Value, error)
	// NextResultSet moves to the next result of the statement (MySQL CALL) and
	// reports whether there is one. A PostgreSQL statement has one.
	NextResultSet() bool
	// Err is the error that ended the reading, if any.
	Err() error
	// Close finishes the statement and says what it did. After an error it
	// still releases everything.
	Close(ctx context.Context) Done
}

// Done is what the server reported about a finished statement.
type Done struct {
	RowsAffected    int64
	HasRowsAffected bool
	Notices         []string
}

// Limits on what a server reports about a statement; it is untrusted.
const (
	maxNotices     = 20
	maxNoticeBytes = 1024
)

// kindDialect maps an engine to the classifier's dialect.
func kindDialect(e Engine) classify.Dialect {
	if e == EngineMySQL {
		return classify.MySQL
	}
	return classify.Postgres
}

// noticeList collects the notices of a statement under the limits above.
type noticeList struct{ items []string }

func (n *noticeList) add(text string) {
	if len(n.items) >= maxNotices {
		return
	}
	text = scrub(text, "", nil)
	if len(text) > maxNoticeBytes {
		text = text[:maxNoticeBytes]
	}
	n.items = append(n.items, text)
}
