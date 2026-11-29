package workitems

import (
	"strconv"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// RevisionConflictError reports an optimistic concurrency mismatch on a work
// item, note, or board and carries the current persisted revision.
type RevisionConflictError struct {
	err             error
	currentRevision uint64
}

func newRevisionConflict(entity string, current uint64) *RevisionConflictError {
	return &RevisionConflictError{
		err:             errcode.New(errcode.WorkitemsRevisionConflict, entity+" revision conflict (current "+strconv.FormatUint(current, 10)+")"),
		currentRevision: current,
	}
}

// Error implements error.
func (e *RevisionConflictError) Error() string { return e.err.Error() }

// Unwrap returns the underlying coded error.
func (e *RevisionConflictError) Unwrap() error { return e.err }

// CurrentRevision returns the persisted revision at the time of conflict.
func (e *RevisionConflictError) CurrentRevision() uint64 { return e.currentRevision }

func errNotFound(msg string) error {
	return errcode.New(errcode.WorkitemsNotFound, msg)
}

func errInvalidKey(msg string) error {
	return errcode.New(errcode.WorkitemsInvalidKey, msg)
}

func errRootNotInWorkspace(rootName string) error {
	return errcode.New(errcode.WorkitemsRootNotInWorkspace, "root "+rootName+" is not in the work item's workspace")
}

func errConfigInvalid(msg string) error {
	return errcode.New(errcode.WorkitemsConfigInvalid, msg)
}

func errVaultLocked() error {
	return errcode.New(errcode.FailedPrecondition, "vault is locked")
}

func errInvalidArg(msg string) error {
	return errcode.New(errcode.InvalidArgument, msg)
}
