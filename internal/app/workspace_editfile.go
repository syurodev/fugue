package app

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"sync"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/workspace"
)

// The editor's file reads and conditional writes (file editor §5.1, FUG-264).
// Content never reaches logs, errors or audit metadata; the version is a hash
// and may.

// WorkspaceRequestMaxBytes is the read cap of the WorkspaceService: one saved
// buffer (1 MiB) plus framing. Only WriteWorkspaceFile and SetOpenFiles may use
// it; the Host API server holds every other method to WorkspaceConfigMaxBytes.
const WorkspaceRequestMaxBytes = workspace.FileReadMaxBytes + 64*1024

// WorkspaceFileView is the app boundary shape of one confined file read
// (host-api v0.18 §5.4, extended by the file editor §5.1). Content is the
// file's text with LF endings, no BOM and no final newline.
type WorkspaceFileView struct {
	Content        string
	TotalLines     int64
	Language       string
	Truncated      bool
	Version        string
	LineEnding     string
	BOM            bool
	FinalNewline   bool
	ReadOnly       bool
	ReadOnlyReason string
	Size           int64
	MtimeNS        int64
}

// WorkspaceFileStamp is the stamp a save answers with.
type WorkspaceFileStamp struct {
	Version string
	Size    int64
	MtimeNS int64
}

// WriteWorkspaceFileCommand is one conditional save. CommandID makes a retry
// answer the first result instead of saving twice.
type WriteWorkspaceFileCommand struct {
	Principal, CommandID                     string
	WorkspaceID, RootName, Path, BaseVersion string
	Content                                  string
}

// CreateWorkspaceFileCommand creates one new file with its first content.
type CreateWorkspaceFileCommand struct {
	Principal             string
	WorkspaceID, RootName string
	Path, Content         string
}

// FileChangedError is workspace.file_changed with the version now on disk, so
// the editor can show its banner without another read. CurrentVersion is empty
// when the file is gone.
type FileChangedError struct {
	cause   *errcode.Error
	version string
}

// Error implements error.
func (e *FileChangedError) Error() string { return e.cause.Error() }

// Unwrap exposes the coded error to errors.As and errcode.CodeOf.
func (e *FileChangedError) Unwrap() error { return e.cause }

// CurrentVersion is the content version on disk when the save was refused.
func (e *FileChangedError) CurrentVersion() string { return e.version }

// ReadFile serves the ReadWorkspaceFile Host API RPC (host-api v0.18 §5.4):
// only the app's client kind may read, the host confines the path, and the
// content is returned per call with no host-side cache.
func (s *WorkspaceService) ReadFile(ctx context.Context, principal, id, rootName, path string, startLine, endLine int64) (*WorkspaceFileView, error) {
	if err := authorizeWorkspaceFileRead(principal); err != nil {
		return nil, err
	}
	if startLine < 0 || endLine < 0 {
		return nil, errcode.New(errcode.InvalidArgument, "line bounds must not be negative")
	}
	read, err := s.domain.ReadFile(ctx, id, rootName, path, startLine, endLine)
	if err != nil {
		return nil, publicWorkspaceError(err)
	}
	return &WorkspaceFileView{
		Content: read.Content, TotalLines: read.TotalLines, Language: read.Language, Truncated: read.Truncated,
		Version: read.Stamp.Version, LineEnding: read.Format.LineEnding, BOM: read.Format.BOM,
		FinalNewline: read.Format.FinalNewline, ReadOnly: read.ReadOnlyReason != "", ReadOnlyReason: read.ReadOnlyReason,
		Size: read.Stamp.Size, MtimeNS: read.Stamp.MtimeNS,
	}, nil
}

// WriteFile serves the WriteWorkspaceFile Host API RPC: app only, conditional
// on BaseVersion, idempotent per command_id. A refused save is not remembered,
// so a retry after the file settles is judged on its own.
func (s *WorkspaceService) WriteFile(ctx context.Context, cmd *WriteWorkspaceFileCommand) (*WorkspaceFileStamp, error) {
	if !IsAppPrincipal(cmd.Principal) {
		return nil, errcode.New(errcode.PermissionDenied, "only the app client may write workspace files")
	}
	if cmd.CommandID == "" || cmd.BaseVersion == "" {
		return nil, errcode.New(errcode.InvalidArgument, "command_id and base_version are required")
	}
	return s.files.writes.do(cmd.CommandID, writeFingerprint(cmd), func() (*WorkspaceFileStamp, error) {
		stamp, err := s.domain.WriteFile(ctx, cmd.WorkspaceID, cmd.RootName, cmd.Path, cmd.BaseVersion, cmd.Content)
		if err != nil {
			return nil, publicWorkspaceError(err)
		}
		s.files.openFiles.Notify(workspace.OpenFileRef{WorkspaceID: cmd.WorkspaceID, RootName: cmd.RootName, Path: cmd.Path})
		return &WorkspaceFileStamp{Version: stamp.Version, Size: stamp.Size, MtimeNS: stamp.MtimeNS}, nil
	})
}

// CreateFile serves the CreateWorkspaceFile Host API RPC: app only. It creates and
// never replaces; the host's confinement, protected paths and size limit are
// those of a save. The content is the file's first text and never reaches a log.
func (s *WorkspaceService) CreateFile(ctx context.Context, cmd *CreateWorkspaceFileCommand) (*WorkspaceFileStamp, error) {
	if !IsAppPrincipal(cmd.Principal) {
		return nil, errcode.New(errcode.PermissionDenied, "only the app client may create workspace files")
	}
	stamp, err := s.domain.CreateFile(ctx, cmd.WorkspaceID, cmd.RootName, cmd.Path, cmd.Content)
	if err != nil {
		return nil, publicWorkspaceError(err)
	}
	s.files.openFiles.Notify(workspace.OpenFileRef{WorkspaceID: cmd.WorkspaceID, RootName: cmd.RootName, Path: cmd.Path})
	return &WorkspaceFileStamp{Version: stamp.Version, Size: stamp.Size, MtimeNS: stamp.MtimeNS}, nil
}

// writeFingerprint identifies a command's content without keeping the content.
func writeFingerprint(cmd *WriteWorkspaceFileCommand) string {
	h := sha256.New()
	for _, part := range []string{cmd.WorkspaceID, cmd.RootName, cmd.Path, cmd.BaseVersion, cmd.Content} {
		h.Write([]byte(part))
		h.Write([]byte{0})
	}
	return hex.EncodeToString(h.Sum(nil))
}

const writeDedupCap = 128

// writeDedup remembers the last writeDedupCap successful saves by command_id.
// One mutex spans lookup, save and store, so a retry that arrives while the
// first attempt is still writing waits for it and gets its result.
type writeDedup struct {
	mu      sync.Mutex
	entries map[string]writeDedupEntry
	order   []string
}

type writeDedupEntry struct {
	fingerprint string
	stamp       *WorkspaceFileStamp
}

func newWriteDedup() *writeDedup { return &writeDedup{entries: make(map[string]writeDedupEntry)} }

func (d *writeDedup) do(commandID, fingerprint string, save func() (*WorkspaceFileStamp, error)) (*WorkspaceFileStamp, error) {
	d.mu.Lock()
	defer d.mu.Unlock()
	if e, ok := d.entries[commandID]; ok {
		if e.fingerprint != fingerprint {
			return nil, errcode.New(errcode.InvalidArgument, "command_id was already used for a different command")
		}
		return e.stamp, nil
	}
	stamp, err := save()
	if err != nil {
		return nil, err
	}
	if len(d.order) >= writeDedupCap {
		delete(d.entries, d.order[0])
		d.order = d.order[1:]
	}
	d.entries[commandID] = writeDedupEntry{fingerprint: fingerprint, stamp: stamp}
	d.order = append(d.order, commandID)
	return stamp, nil
}

// fileErrorCode maps the file-level domain codes to their public ones.
func fileErrorCode(code workspace.Code) (errcode.Code, string) {
	type public struct {
		code    errcode.Code
		message string
	}
	known := map[workspace.Code]public{
		workspace.ErrPathOutsideRoot:  {errcode.WorkspacePathOutsideRoot, "the path is outside the workspace root"},
		workspace.ErrFileNotFound:     {errcode.WorkspaceFileNotFound, "the file was not found in the workspace root"},
		workspace.ErrFileTooLarge:     {errcode.WorkspaceFileTooLarge, "the file exceeds the 1 MiB limit"},
		workspace.ErrNotText:          {errcode.WorkspaceNotText, "the file is not UTF-8 text"},
		workspace.ErrFileChanged:      {errcode.WorkspaceFileChanged, "the file changed on disk since it was read"},
		workspace.ErrFileReadOnly:     {errcode.WorkspaceFileReadOnly, "the file is read-only"},
		workspace.ErrFileExists:       {errcode.WorkspaceFileExists, "something already exists at the path"},
		workspace.ErrCreateInvalid:    {errcode.WorkspaceCreateInvalid, "the file name, place or content is not allowed for a new query file"},
		workspace.ErrTooManyOpenFiles: {errcode.InvalidArgument, "too many files are open (at most 256)"},
	}
	if p, ok := known[code]; ok {
		return p.code, p.message
	}
	return errcode.Internal, workspaceOperationFailedMessage
}
