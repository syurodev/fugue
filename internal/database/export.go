package database

import (
	"bufio"
	"context"
	"errors"
	"io"
	"io/fs"
	"os"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// MaxExportBytes is the largest export file; a bigger one is removed.
const MaxExportBytes = 4 << 30

// ExportInput is an ExportResult request.
type ExportInput struct {
	SessionID, WorkspaceID string
	// SQL is exactly one read statement; it runs again on the session's
	// connection, so a SET or a temp table of the session still applies.
	SQL    string
	Format ExportFormat
	// GrantToken is the one-time token of the file the save dialog chose. The
	// input has no path: only a grant the main process registered names a file.
	GrantToken string
	// Owner is the host connection that sends the request, never a field of the
	// wire request; the grant opens only for the connection that registered it.
	Owner string
	// Overwrite confirms replacing a file that exists.
	Overwrite bool
	// OmitHeader leaves the header row out of a CSV or TSV file.
	OmitHeader bool
	// Schema (may be empty) and Table name the table of an SQL INSERT export.
	Schema, Table string
}

// ExportOutput says what was written.
type ExportOutput struct {
	Rows  int64
	Bytes int64
}

// ExportResult streams the rows of a read statement to the file a grant names
// (database.mdx §6). The grant is the only way to name a file: it comes from the
// save dialog of the main process, which the renderer cannot reach, and is spent
// here once. Nothing is limited to 50,000 rows. The file is written beside its destination
// and moved into place at the end, so a failed or canceled export leaves no
// partial file and never follows a symlink.
func (s *Service) ExportResult(ctx context.Context, in *ExportInput) (ExportOutput, error) {
	if len(in.SQL) > MaxSQLBytes {
		return ExportOutput{}, errcode.New(errcode.DatabaseSQLTooLarge, "the SQL is too large")
	}
	sess, c, err := s.sessionOwnDB(ctx, in.SessionID, in.WorkspaceID)
	if err != nil {
		return ExportOutput{}, err
	}
	stmt, table, err := checkExport(in, c)
	if err != nil {
		return ExportOutput{}, err
	}
	target, err := s.spendGrant(in)
	if err != nil {
		return ExportOutput{}, err
	}
	defer target.close()
	runCtx, cancel := context.WithCancel(context.WithoutCancel(ctx))
	defer cancel()
	if beginErr := sess.begin(cancel, s.clk.Now()); beginErr != nil {
		return ExportOutput{}, beginErr
	}
	defer func() { sess.end(s.clk.Now()) }()
	stop := context.AfterFunc(ctx, func() { sess.conn.Cancel(ctx, cancel) })
	defer stop()
	if err = s.requireTrusted(ctx, runCtx, sess); err != nil {
		return ExportOutput{}, err
	}
	s.closeCursor(ctx, sess)
	return s.writeExport(runCtx, sess, c, stmt, in, target, table)
}

// spendGrant spends the grant of an export and opens its target file; the caller
// closes the target.
func (s *Service) spendGrant(in *ExportInput) (*exportTarget, error) {
	grant, err := s.grants.lookup(in.GrantToken, in.Owner, in.SessionID, in.WorkspaceID, s.clk.Now())
	if err != nil {
		return nil, err
	}
	// Every attempt that gets this far spends the grant, a refusal for an
	// existing file included, so a retry needs a new dialog and the ledger of the
	// hostlink, which spends the same way, never disagrees with the host.
	if !s.grants.spend(in.GrantToken) {
		return nil, errGrantInvalid()
	}
	target, err := resolveExportPath(grant.path)
	if err != nil {
		return nil, err
	}
	if (target.exists && !in.Overwrite) || (in.Overwrite && !grant.overwriteAllowed) {
		target.close()
		if in.Overwrite {
			return nil, errcode.New(errcode.DatabaseExportExists, "the save dialog did not confirm replacing a file")
		}
		return nil, errcode.New(errcode.DatabaseExportExists, "the export file exists")
	}
	return target, nil
}

// checkExport validates what the export asks for before anything runs: one read
// statement, a known format and, for SQL INSERT, a table name.
func checkExport(in *ExportInput, c *Connection) (*classify.Statement, []string, error) {
	stmts := classify.Split(in.SQL, kindDialect(c.Engine))
	if len(stmts) != 1 || stmts[0].Kind != classify.Read {
		return nil, nil, errcode.New(errcode.DatabaseExportInvalid, "an export needs exactly one read statement")
	}
	if _, ok := newRowWriter(in.Format, io.Discard, c.Engine, nil, false); !ok {
		return nil, nil, errcode.New(errcode.DatabaseExportInvalid, "the export format is not supported")
	}
	if in.OmitHeader && in.Format != FormatCSV && in.Format != FormatTSV {
		return nil, nil, errcode.New(errcode.DatabaseExportInvalid, "only a CSV or TSV export can leave out the header")
	}
	table := tableName(in)
	if in.Format == FormatSQL && len(table) == 0 {
		return nil, nil, errcode.New(errcode.DatabaseExportInvalid, "an SQL export needs a table name")
	}
	return &stmts[0], table, nil
}

func tableName(in *ExportInput) []string {
	if in.Table == "" || len(in.Table) > MaxIdentBytes || len(in.Schema) > MaxIdentBytes {
		return nil
	}
	if in.Schema == "" {
		return []string{in.Table}
	}
	return []string{in.Schema, in.Table}
}

func (s *Service) writeExport(ctx context.Context, sess *session, c *Connection, st *classify.Statement, in *ExportInput, target *exportTarget, table []string) (ExportOutput, error) {
	tmpID, err := s.ids.NewID()
	if err != nil {
		return ExportOutput{}, errcode.Wrap(errcode.Internal, "create an export id", err)
	}
	tmp := ".fugue-export-" + tmpID
	file, err := target.root.OpenFile(tmp, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return ExportOutput{}, badExportPath("the file cannot be created in the directory")
	}
	defer func() {
		// Whatever ended the export, no temporary file stays behind.
		if rmErr := target.root.Remove(tmp); rmErr != nil && !errors.Is(rmErr, fs.ErrNotExist) {
			s.log.WarnContext(ctx, "remove database export temporary file failed")
		}
	}()
	out, err := s.stream(ctx, sess, c, st, in, file, table)
	if closeErr := file.Close(); err == nil && closeErr != nil {
		err = errcode.Wrap(errcode.Internal, "close the export file", closeErr)
	}
	if err != nil {
		return ExportOutput{}, err
	}
	if err := place(target, tmp, in.Overwrite); err != nil {
		return ExportOutput{}, err
	}
	return out, nil
}

// place moves the finished file to its destination. Without overwrite a hard
// link fails if anything is there, so a file that appeared meanwhile survives.
func place(target *exportTarget, tmp string, overwrite bool) error {
	if overwrite {
		if err := target.root.Rename(tmp, target.base); err != nil {
			return badExportPath("the file cannot be replaced")
		}
		return nil
	}
	if err := target.root.Link(tmp, target.base); err != nil {
		if errors.Is(err, fs.ErrExist) {
			return errcode.New(errcode.DatabaseExportExists, "the export file exists")
		}
		return badExportPath("the file cannot be created")
	}
	return nil
}

// stream runs the statement and writes every row.
func (s *Service) stream(ctx context.Context, sess *session, c *Connection, st *classify.Statement, in *ExportInput, file *os.File, table []string) (ExportOutput, error) {
	limited := &limitWriter{w: file, left: MaxExportBytes}
	buf := bufio.NewWriterSize(limited, 64*1024)
	w, _ := newRowWriter(in.Format, buf, c.Engine, table, in.OmitHeader)
	rs, err := sess.conn.Query(ctx, st.Text)
	if err != nil {
		return ExportOutput{}, errcode.Wrap(errcode.CodeOf(err), "run the export statement", err)
	}
	defer rs.Close(ctx)
	if headErr := w.header(rs.Columns()); headErr != nil {
		return ExportOutput{}, headErr
	}
	rows, err := writeRows(rs, w)
	if err != nil {
		return ExportOutput{}, err
	}
	if footErr := w.footer(); footErr != nil {
		return ExportOutput{}, footErr
	}
	if flushErr := buf.Flush(); flushErr != nil {
		return ExportOutput{}, ioErr(flushErr)
	}
	if syncErr := file.Sync(); syncErr != nil {
		return ExportOutput{}, errcode.Wrap(errcode.Internal, "sync the export file", syncErr)
	}
	return ExportOutput{Rows: rows, Bytes: MaxExportBytes - limited.left}, nil
}

// writeRows writes every row of rs. A cell cut at the FetchCell limit fails the
// export instead of being written short.
func writeRows(rs RowSet, w rowWriter) (int64, error) {
	var rows int64
	for rs.Next() {
		vals, err := rs.Scan(ExportMode())
		if err != nil {
			return rows, errcode.Wrap(errcode.CodeOf(err), "read an export row", err)
		}
		if anyTruncated(vals) {
			return rows, errcode.New(errcode.DatabaseExportTooLarge, "a cell is larger than 16 MiB")
		}
		if err := w.row(vals); err != nil {
			return rows, err
		}
		rows++
	}
	if err := rs.Err(); err != nil {
		return rows, errcode.Wrap(errcode.CodeOf(err), "read the export rows", err)
	}
	return rows, nil
}

func anyTruncated(vals []Value) bool {
	for i := range vals {
		if vals[i].Truncated {
			return true
		}
	}
	return false
}

var errExportLimit = errcode.New(errcode.DatabaseExportTooLarge, "the export is larger than 4 GiB")

// ioErr wraps a failure to write an export, keeping the code of ours that a
// writer below it may have raised.
func ioErr(err error) error {
	if err == nil {
		return nil
	}
	return errcode.Wrap(errcode.CodeOf(err), "write the export", err)
}

// limitWriter stops a write that would pass the export size limit.
type limitWriter struct {
	w    io.Writer
	left int64
}

func (l *limitWriter) Write(p []byte) (int, error) {
	if int64(len(p)) > l.left {
		return 0, errExportLimit
	}
	l.left -= int64(len(p))
	n, err := l.w.Write(p)
	if err != nil {
		return n, errcode.Wrap(errcode.Internal, "write the export file", err)
	}
	return n, nil
}
