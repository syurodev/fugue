package app

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"io/fs"
	"log/slog"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	vendorTraceDirName    = "vendor-trace"
	defaultTraceMaxBytes  = int64(50 * 1024 * 1024)
	defaultTraceMaxFiles  = 20
	vendorTraceBufferSize = 1024
)

type vendorTraceLine struct {
	Time      string `json:"time"`
	SessionID string `json:"session_id"`
	Vendor    string `json:"vendor"`
	Stream    string `json:"stream"`
	Data      string `json:"data,omitempty"`
	Truncated bool   `json:"truncated,omitempty"`
}

type queuedTraceChunk struct {
	when   time.Time
	stream process.Stream
	data   []byte
}

// vendorTraceTap tees raw vendor process I/O into a per-session JSONL file
// under <dataDir>/logs/vendor-trace/<session_id>.jsonl. Writes are buffered on
// a supervised goroutine and never block or fail the vendor session.
type vendorTraceTap struct {
	dataDir    string
	sessionID  string
	vendorName string
	clk        clock.Clock
	redact     func(string) string
	logger     *slog.Logger
	maxBytes   int64
	maxFiles   int

	mu       sync.Mutex
	closed   bool
	disabled atomic.Bool
	errOnce  sync.Once
	ch       chan queuedTraceChunk
	done     chan struct{}
}

func newVendorTraceTap(
	ctx context.Context,
	dataDir, sessionID, vendorName string,
	clk clock.Clock,
	redact func(string) string,
	logger *slog.Logger,
	spawn func(string, func(context.Context) error) *supervise.Task,
	maxBytes int64,
	maxFiles int,
) *vendorTraceTap {
	if dataDir == "" || !isSafeTraceSessionID(sessionID) {
		return nil
	}
	if clk == nil {
		clk = clock.Real{}
	}
	if logger == nil {
		logger = slog.Default()
	}
	if maxBytes <= 0 {
		maxBytes = defaultTraceMaxBytes
	}
	if maxFiles <= 0 {
		maxFiles = defaultTraceMaxFiles
	}
	t := &vendorTraceTap{
		dataDir:    dataDir,
		sessionID:  sessionID,
		vendorName: vendorName,
		clk:        clk,
		redact:     redact,
		logger:     logger,
		maxBytes:   maxBytes,
		maxFiles:   maxFiles,
		ch:         make(chan queuedTraceChunk, vendorTraceBufferSize),
		done:       make(chan struct{}),
	}
	if spawn != nil {
		spawn("vendor-trace-"+sessionID, t.run)
	} else {
		supervise.Go(ctx, "vendor-trace-"+sessionID, t.run)
	}
	return t
}

func isSafeTraceSessionID(id string) bool {
	return id != "" && id != "." && id != ".." &&
		!strings.ContainsAny(id, `/\`) && filepath.Base(id) == id
}

// Tap enqueues one raw stream chunk without blocking.
func (t *vendorTraceTap) Tap(stream process.Stream, data []byte) {
	if t == nil || len(data) == 0 || t.disabled.Load() {
		return
	}
	copied := make([]byte, len(data))
	copy(copied, data)
	chunk := queuedTraceChunk{when: t.clk.Now(), stream: stream, data: copied}

	t.mu.Lock()
	if !t.closed && !t.disabled.Load() {
		select {
		case t.ch <- chunk:
		default:
		}
	}
	t.mu.Unlock()
}

// Close flushes buffered trace entries and closes the trace file.
func (t *vendorTraceTap) Close() {
	if t == nil {
		return
	}
	t.mu.Lock()
	if !t.closed {
		t.closed = true
		close(t.ch)
	}
	t.mu.Unlock()
	<-t.done
}

func (t *vendorTraceTap) run(context.Context) error {
	defer close(t.done)

	file, err := openVendorTraceFile(t.dataDir, t.sessionID, t.maxFiles)
	if err != nil {
		t.failOnce(err)
		t.drain()
		return nil
	}
	bw := bufio.NewWriterSize(file, 32*1024)
	var written int64
	truncated := false

	for chunk := range t.ch {
		if truncated || t.disabled.Load() {
			continue
		}
		line, encErr := t.encodeChunk(chunk)
		if encErr != nil {
			t.failOnce(encErr)
			continue
		}
		if written+int64(len(line)) > t.maxBytes {
			t.writeTruncatedLine(bw, chunk.when)
			truncated = true
			t.disabled.Store(true)
			continue
		}
		if _, wErr := bw.Write(line); wErr != nil {
			t.failOnce(wErr)
			continue
		}
		written += int64(len(line))
	}

	if err := bw.Flush(); err != nil {
		t.failOnce(err)
	}
	if err := file.Close(); err != nil {
		t.failOnce(err)
	}
	return nil
}

func (t *vendorTraceTap) drain() {
	for range t.ch {
	}
}

func (t *vendorTraceTap) encodeChunk(chunk queuedTraceChunk) ([]byte, error) {
	payload := string(chunk.data)
	if t.redact != nil {
		payload = t.redact(payload)
	}
	entry := vendorTraceLine{
		Time:      chunk.when.UTC().Format(time.RFC3339Nano),
		SessionID: t.sessionID,
		Vendor:    t.vendorName,
		Stream:    string(chunk.stream),
		Data:      payload,
	}
	b, err := json.Marshal(entry)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "marshal vendor trace line", err)
	}
	return append(b, '\n'), nil
}

func (t *vendorTraceTap) writeTruncatedLine(bw *bufio.Writer, when time.Time) {
	entry := vendorTraceLine{
		Time:      when.UTC().Format(time.RFC3339Nano),
		SessionID: t.sessionID,
		Vendor:    t.vendorName,
		Stream:    "trace",
		Data:      "truncated",
		Truncated: true,
	}
	if b, err := json.Marshal(entry); err == nil {
		if _, wErr := bw.Write(append(b, '\n')); wErr != nil {
			t.failOnce(wErr)
		}
	}
}

func (t *vendorTraceTap) failOnce(err error) {
	t.disabled.Store(true)
	t.errOnce.Do(func() {
		t.logger.Warn("vendor trace write failed; disabling trace for session",
			"session_id", t.sessionID,
			"error_code", string(errcode.CodeOf(err)),
		)
	})
}

func openVendorTraceFile(dataDir, sessionID string, maxFiles int) (*os.File, error) {
	root, err := os.OpenRoot(dataDir)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "open data directory for vendor trace", err)
	}
	defer closeRootBestEffort(root)

	logsRoot, err := ensurePrivateSubdir(root, "logs")
	if err != nil {
		return nil, err
	}
	defer closeRootBestEffort(logsRoot)

	traceRoot, err := ensurePrivateSubdir(logsRoot, vendorTraceDirName)
	if err != nil {
		return nil, err
	}
	defer closeRootBestEffort(traceRoot)

	pruneOldTraceFiles(traceRoot, sessionID+".jsonl", maxFiles)

	name := sessionID + ".jsonl"
	f, err := traceRoot.OpenFile(name, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "open vendor trace file", err)
	}
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() || info.Mode().Perm() != 0o600 {
		closeFileBestEffort(f)
		return nil, errcode.New(errcode.PermissionDenied, "vendor trace file has unsafe permissions")
	}
	return f, nil
}

func closeFileBestEffort(f *os.File) {
	if f != nil {
		if err := f.Close(); err != nil {
			return
		}
	}
}

func ensurePrivateSubdir(parent *os.Root, name string) (*os.Root, error) {
	if err := parent.Mkdir(name, 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
		return nil, errcode.Wrap(errcode.Internal, "create "+name+" directory", err)
	}
	sub, err := parent.OpenRoot(name)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "open "+name+" directory", err)
	}
	info, err := sub.Stat(".")
	if err != nil || !info.IsDir() || info.Mode().Perm() != 0o700 {
		closeRootBestEffort(sub)
		return nil, errcode.New(errcode.PermissionDenied, name+" directory has unsafe permissions")
	}
	return sub, nil
}

func closeRootBestEffort(r *os.Root) {
	if r != nil {
		if err := r.Close(); err != nil {
			return
		}
	}
}

type traceFileEntry struct {
	name    string
	modTime time.Time
}

func pruneOldTraceFiles(traceRoot *os.Root, currentName string, maxFiles int) {
	if maxFiles <= 0 {
		return
	}
	dir, err := traceRoot.Open(".")
	if err != nil {
		return
	}
	defer closeFileBestEffort(dir)
	entries, err := dir.ReadDir(-1)
	if err != nil {
		return
	}
	files := make([]traceFileEntry, 0, len(entries))
	for _, entry := range entries {
		name := entry.Name()
		if name == currentName || !strings.HasSuffix(name, ".jsonl") {
			continue
		}
		info, statErr := traceRoot.Lstat(name)
		if statErr != nil || !info.Mode().IsRegular() {
			continue
		}
		files = append(files, traceFileEntry{name: name, modTime: info.ModTime()})
	}
	sort.Slice(files, func(i, j int) bool {
		if files[i].modTime.Equal(files[j].modTime) {
			return files[i].name > files[j].name
		}
		return files[i].modTime.After(files[j].modTime)
	})
	// Keep at most maxFiles-1 existing files so adding currentName stays within maxFiles.
	for i := maxFiles - 1; i < len(files); i++ {
		if rmErr := traceRoot.Remove(files[i].name); rmErr != nil {
			continue
		}
	}
}

func (m *VendorSessions) maybeTraceTap(ctx context.Context, spec *vendor.StartSpec, vendorName string) process.FrameTap {
	if !m.deps.VendorTrace || m.deps.DataDir == "" || spec.FrameTap != nil {
		return nil
	}
	tap := newVendorTraceTap(ctx, m.deps.DataDir, spec.SessionID, vendorName, m.deps.Clock, m.deps.Transcripts.RedactString, m.deps.Logger, m.spawn, 0, 0)
	spec.FrameTap = tap
	return tap
}
