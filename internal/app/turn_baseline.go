package app

// The File | Diff baseline (file editor §4.4, FE-14). The turn-start snapshot
// the host already takes for turn diffs is released as soon as the turn's diff
// is computed, so the bytes the File slot needs are copied out of it first: for
// the text files the turn changed, the content they had when the turn started.
// The copies are bounded (files per turn, bytes per file, bytes per session),
// live in memory only, and go when the session's actor ends. Nothing here runs
// while the host is idle: it is one batched read at the end of a turn that
// already snapshots, and a lookup when the app asks.

import (
	"context"
	"fmt"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/snapshot"
	"github.com/syurodev/fugue/internal/workspace"
)

const (
	// TurnBaselineFileCap is the largest file whose start-of-turn content is
	// kept: the editor's own file limit (1 MiB).
	TurnBaselineFileCap = workspace.FileReadMaxBytes
	// turnBaselineFilesPerTurn bounds how many files of one turn are read.
	turnBaselineFilesPerTurn = 16
	// turnBaselineSessionBytes bounds what one session holds across its turns.
	turnBaselineSessionBytes = 4 << 20
	// turnBaselineSessionFiles bounds the files one session holds across its turns.
	turnBaselineSessionFiles = 64
)

// Statuses of a ReadTurnBaseline answer.
const (
	TurnBaselineAvailable = "available"
	TurnBaselineTooLarge  = "too_large"
	TurnBaselineNone      = "none"
)

// TurnBaselineReader is the optional port, next to TurnSnapshotter, that reads
// files of a turn's start tree in one batch. A snapshotter without it keeps no
// baselines and the app falls back to the last version a tab saw.
type TurnBaselineReader interface {
	ReadBaselines(ctx context.Context, snap TurnSnapshot, beforeTree string, paths []string, maxBytes int64) (map[string]snapshot.Blob, error)
}

// ReadBaselines reads files of the turn's start tree.
func (e *engineTurnSnapshots) ReadBaselines(ctx context.Context, snap TurnSnapshot, beforeTree string, paths []string, maxBytes int64) (map[string]snapshot.Blob, error) {
	repo, err := e.engine.Open(ctx, snap.WorkDir)
	if err != nil {
		return nil, fmt.Errorf("open the shadow repository: %w", err)
	}
	blobs, err := repo.FileContents(ctx, beforeTree, paths, maxBytes)
	if err != nil {
		return nil, fmt.Errorf("read the turn start files: %w", err)
	}
	return blobs, nil
}

// TurnBaselineView is what ReadTurnBaseline answers: the file as it was when the
// turn named by TurnID started, in the editor's buffer form.
type TurnBaselineView struct {
	Status      string
	TurnID      string
	Content     string
	FileExisted bool
}

type turnBaselineEntry struct {
	turnID   string
	text     string
	existed  bool
	tooLarge bool
}

type sessionBaselines struct {
	// workDir is the session's working directory with symlinks resolved; entry
	// keys are relative to it.
	workDir string
	files   map[string]turnBaselineEntry
	// order lists the keys of files, oldest turn first, for eviction.
	order []string
	bytes int
}

// turnBaselines holds the baselines of every session of the host.
type turnBaselines struct {
	mu       sync.Mutex
	sessions map[string]*sessionBaselines
}

func newTurnBaselines() *turnBaselines {
	return &turnBaselines{sessions: make(map[string]*sessionBaselines)}
}

// put records what one turn started with. A file the turn changed again replaces
// its older entry; when the session is over its bounds the oldest entries go.
func (b *turnBaselines) put(sessionID, workDir string, entries map[string]turnBaselineEntry, order []string) {
	b.mu.Lock()
	defer b.mu.Unlock()
	s := b.sessions[sessionID]
	if s == nil || s.workDir != workDir {
		s = &sessionBaselines{workDir: workDir, files: make(map[string]turnBaselineEntry)}
		b.sessions[sessionID] = s
	}
	for _, key := range order {
		if old, held := s.files[key]; held {
			s.bytes -= len(old.text)
			s.order = removeKey(s.order, key)
		}
		entry := entries[key]
		s.files[key] = entry
		s.bytes += len(entry.text)
		s.order = append(s.order, key)
	}
	for len(s.order) > 0 && (s.bytes > turnBaselineSessionBytes || len(s.order) > turnBaselineSessionFiles) {
		oldest := s.order[0]
		s.bytes -= len(s.files[oldest].text)
		delete(s.files, oldest)
		s.order = s.order[1:]
	}
}

func removeKey(order []string, key string) []string {
	for i, k := range order {
		if k == key {
			return append(order[:i:i], order[i+1:]...)
		}
	}
	return order
}

// lookup finds the baseline of the file at abs (canonical, absolute).
func (b *turnBaselines) lookup(sessionID, abs string) (turnBaselineEntry, bool) {
	b.mu.Lock()
	defer b.mu.Unlock()
	s := b.sessions[sessionID]
	if s == nil {
		return turnBaselineEntry{}, false
	}
	rel, err := filepath.Rel(s.workDir, abs)
	if err != nil || rel == "." || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return turnBaselineEntry{}, false
	}
	entry, ok := s.files[filepath.ToSlash(rel)]
	return entry, ok
}

// drop forgets everything a session held.
func (b *turnBaselines) drop(sessionID string) {
	b.mu.Lock()
	defer b.mu.Unlock()
	delete(b.sessions, sessionID)
}

// baselineCandidates picks the files of a turn worth keeping: text files that
// were modified (their content is read) or added (the baseline is empty). The
// list is bounded; a file past the bound simply has no baseline.
func baselineCandidates(changes *TurnChanges) (modified, added []string) {
	for i := range changes.Files {
		c := &changes.Files[i]
		if c.Binary() || len(modified)+len(added) >= turnBaselineFilesPerTurn {
			continue
		}
		switch c.Kind {
		case snapshot.ChangeModified:
			modified = append(modified, c.Path)
		case snapshot.ChangeAdded:
			added = append(added, c.Path)
		case snapshot.ChangeDeleted:
		}
	}
	return modified, added
}

// captureTurnBaselines keeps the start-of-turn content of the files the turn
// changed, before the snapshot pair is released. It never fails the turn: a
// read that errors or times out keeps nothing, and the app falls back.
func (a *vendorSessionActor) captureTurnBaselines(ctx context.Context, turnID string, start TurnSnapshot, changes *TurnChanges) {
	reader, ok := a.manager.deps.TurnSnapshots.(TurnBaselineReader)
	if !ok || changes.BeforeTree == "" || a.manager.baselines == nil {
		return
	}
	modified, added := baselineCandidates(changes)
	if len(modified)+len(added) == 0 {
		return
	}
	var blobs map[string]snapshot.Blob
	if len(modified) > 0 {
		read, err := capped(ctx, a.manager, "turn-baseline-"+a.info.ID, func(taskCtx context.Context) (map[string]snapshot.Blob, error) {
			return reader.ReadBaselines(taskCtx, start, changes.BeforeTree, modified, TurnBaselineFileCap)
		})
		if err != nil {
			a.manager.deps.Logger.WarnContext(ctx, "the turn baselines were not read", "error_code", string(errcode.CodeOf(err)))
			return
		}
		blobs = read
	}
	entries, order := baselineEntries(turnID, added, modified, blobs)
	workDir := start.WorkDir
	if real, err := filepath.EvalSymlinks(workDir); err == nil {
		workDir = real
	}
	a.manager.baselines.put(a.info.ID, workDir, entries, order)
}

// baselineEntries turns what was read into entries: a created file has an empty
// baseline, a modified text file its content in the buffer's form, and a file
// over the cap only a marker. Binary and unreadable files get none.
func baselineEntries(turnID string, added, modified []string, blobs map[string]snapshot.Blob) (entries map[string]turnBaselineEntry, order []string) {
	entries = make(map[string]turnBaselineEntry, len(added)+len(modified))
	for _, path := range added {
		entries[path] = turnBaselineEntry{turnID: turnID}
		order = append(order, path)
	}
	for _, path := range modified {
		blob := blobs[path]
		switch {
		case blob.TooLarge:
			entries[path] = turnBaselineEntry{turnID: turnID, existed: true, tooLarge: true}
		case blob.Missing || !isEditableText(blob.Content):
			continue
		default:
			entries[path] = turnBaselineEntry{turnID: turnID, existed: true, text: workspace.EditableText(blob.Content)}
		}
		order = append(order, path)
	}
	return entries, order
}

// isEditableText reports whether raw is UTF-8 text without NUL bytes, the files
// the editor opens.
func isEditableText(raw []byte) bool {
	return utf8.Valid(raw) && !slices.Contains(raw, 0)
}

// TurnBaseline answers the baseline of the file at abs for one session: its
// content when the turn that last changed it started, or why there is none.
func (m *VendorSessions) TurnBaseline(sessionID, abs string) TurnBaselineView {
	entry, ok := m.baselines.lookup(sessionID, abs)
	switch {
	case !ok:
		return TurnBaselineView{Status: TurnBaselineNone}
	case entry.tooLarge:
		return TurnBaselineView{Status: TurnBaselineTooLarge, TurnID: entry.turnID, FileExisted: true}
	default:
		return TurnBaselineView{Status: TurnBaselineAvailable, TurnID: entry.turnID, Content: entry.text, FileExisted: entry.existed}
	}
}
