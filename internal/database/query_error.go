package database

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// QueryError is a statement that failed on the server. Error carries only the
// fixed text of the code; the server's own text, which is untrusted, is in
// Detail after cleaning.
type QueryError struct {
	err    *errcode.Error
	Detail ErrorDetail
}

// ErrorDetail is what a server said about a failed statement.
type ErrorDetail struct {
	SQLState string
	// Message has the user and password removed, control characters dropped and
	// is cut at 2 KiB.
	Message string
	// Position is the 1-based character offset in the statement, 0 if unknown.
	Position int
}

// Error implements error.
func (e *QueryError) Error() string { return e.err.Error() }

// Unwrap exposes the code to errors.As and errcode.CodeOf.
func (e *QueryError) Unwrap() error { return e.err }

func newQueryError(code errcode.Code, state, message string, position int, spec *Spec) *QueryError {
	text := "the statement failed"
	if code == errcode.Canceled {
		text = "the statement was canceled"
	}
	return &QueryError{
		err:    errcode.New(code, text),
		Detail: ErrorDetail{SQLState: cleanName(state), Message: scrub(message, spec.User, spec.Password), Position: max(position, 0)},
	}
}

// transportQueryError is a failure that is not the server's answer: a lost
// connection, a timeout, or a canceled context.
func transportQueryError(err error, spec *Spec) error {
	switch {
	case errors.Is(err, context.Canceled):
		return newQueryError(errcode.Canceled, "", "", 0, spec)
	case errors.Is(err, context.DeadlineExceeded):
		return newQueryError(errcode.DatabaseTimeout, "", "", 0, spec)
	}
	if code, ok := classifyTransport(err); ok {
		return newQueryError(code, "", "", 0, spec)
	}
	return newQueryError(errcode.DatabaseUnreachable, "", "", 0, spec)
}
