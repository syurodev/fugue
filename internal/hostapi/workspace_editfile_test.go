package hostapi

import (
	"errors"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/platform/errcode"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// versionedError is an error that carries a content version, as the app's
// FileChangedError does.
type versionedError struct {
	cause   *errcode.Error
	version string
}

func (e *versionedError) Error() string          { return e.cause.Error() }
func (e *versionedError) Unwrap() error          { return e.cause }
func (e *versionedError) CurrentVersion() string { return e.version }

// TestFileChangedCarriesTheCurrentVersionInTheErrorDetail pins the wire half of
// workspace.file_changed: the editor reads the version from the typed detail.
func TestFileChangedCarriesTheCurrentVersionInTheErrorDetail(t *testing.T) {
	t.Parallel()
	err := toConnectError(t.Context(), nil, &versionedError{
		cause: errcode.New(errcode.WorkspaceFileChanged, "the file changed on disk since it was read"), version: "abc123",
	})
	var cerr *connect.Error
	if !errors.As(err, &cerr) || cerr.Code() != connect.CodeFailedPrecondition {
		t.Fatalf("error = %v, want a connect error with failed_precondition", err)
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
	if detail == nil || detail.Code != string(errcode.WorkspaceFileChanged) || detail.CurrentVersion != "abc123" {
		t.Fatalf("detail = %+v, want code %s and version abc123", detail, errcode.WorkspaceFileChanged)
	}
}
