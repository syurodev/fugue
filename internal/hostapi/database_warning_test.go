package hostapi

import (
	"errors"
	"testing"

	"connectrpc.com/connect"
	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// reasonedError is an error that names why a run needs the user's
// acknowledgment, as the database service's WarningRequiredError does.
type reasonedError struct {
	cause   *errcode.Error
	reasons []string
}

func (e *reasonedError) Error() string            { return e.cause.Error() }
func (e *reasonedError) Unwrap() error            { return e.cause }
func (e *reasonedError) WarningReasons() []string { return e.reasons }

// TestWarningRequiredCarriesItsReasonsInTheErrorDetail pins the wire half of the
// prod warning (FUG-293): the refusal names why, in fixed words, so the dialog
// can show the reason without classifying SQL itself.
func TestWarningRequiredCarriesItsReasonsInTheErrorDetail(t *testing.T) {
	t.Parallel()
	err := toConnectError(t.Context(), nil, errcode.Wrap(errcode.DatabaseWarningRequired, "run database query", &reasonedError{
		cause:   errcode.New(errcode.DatabaseWarningRequired, "the connection is prod and the statement writes"),
		reasons: []string{"ddl", "no_where"},
	}))
	var cerr *connect.Error
	if !errors.As(err, &cerr) || cerr.Code() != connect.CodeFailedPrecondition {
		t.Fatalf("error = %v, want failed_precondition", err)
	}
	var detail *hostv1.ErrorDetail
	for _, d := range cerr.Details() {
		msg, valueErr := d.Value()
		if valueErr != nil {
			t.Fatal(valueErr)
		}
		if typed, ok := msg.(*hostv1.ErrorDetail); ok {
			detail = typed
		}
	}
	if detail == nil || detail.Code != string(errcode.DatabaseWarningRequired) {
		t.Fatalf("detail = %+v, want code %s", detail, errcode.DatabaseWarningRequired)
	}
	if diff := cmp.Diff([]string{"ddl", "no_where"}, detail.WarningReasons); diff != "" {
		t.Fatalf("reasons (-want +got):\n%s", diff)
	}
}
