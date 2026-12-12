package sshconn

import (
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"log/slog"
	"os"
	"path"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"syscall"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Include glob limits. A pattern is expanded by listing directories, and
// symlinks inside ~/.ssh can loop, so the work is bounded.
const (
	// MaxIncludePatternParts is the most path components in one Include pattern.
	MaxIncludePatternParts = 8
	// MaxIncludeMatches is the most files all Include patterns of one import may match.
	MaxIncludeMatches = 64
	// maxGlobOps is the most directory operations all Include globs of one
	// import may cause together.
	maxGlobOps = 16384
)

// importer reads <home>/.ssh/config and the files it includes through an
// os.Root on ~/.ssh: every open is confined to that directory by the kernel
// interface, so a symlink swapped in after a check cannot lead out of it.
type importer struct {
	p       parser
	log     *slog.Logger
	root    *os.Root
	dirs    []string // the ~/.ssh spellings an absolute pattern may use
	files   int
	matches int
	globOps int
	stack   []os.FileInfo
}

// ImportConfig reads home/.ssh/config only. Include lines are followed for
// files that stay inside home/.ssh (symlinks included), at most 8 files and
// depth 3. A missing file is an empty result. A main file that is too large
// or has an over-long line is refused with the line number and a reason code
// in the error message. A nil log uses slog.Default.
func ImportConfig(ctx context.Context, log *slog.Logger, home, localUser string) (ImportResult, error) {
	if home == "" {
		return ImportResult{}, errcode.New(errcode.Unavailable, "the home directory is unknown")
	}
	if err := ctx.Err(); err != nil {
		return ImportResult{}, errcode.Wrap(errcode.Canceled, "import ssh config", err)
	}
	if log == nil {
		log = slog.Default()
	}
	sshDir := filepath.Join(home, ".ssh")
	root, err := os.OpenRoot(sshDir)
	if errors.Is(err, fs.ErrNotExist) {
		return ImportResult{}, nil
	}
	if err != nil {
		return ImportResult{}, errcode.New(errcode.SSHImportInvalid, "line 0: "+ReasonUnreadable)
	}
	im := &importer{root: root, dirs: []string{sshDir}, log: log}
	defer im.closeRoot()
	if resolved, evalErr := filepath.EvalSymlinks(sshDir); evalErr == nil && resolved != sshDir {
		im.dirs = append(im.dirs, resolved)
	}
	im.p = parser{env: parseEnv{home: home, user: localUser}}
	im.p.include = func(file, line, depth int, patterns []string) { im.followInclude(ctx, file, line, depth, patterns) }
	data, info, reason := im.readMain(home, sshDir)
	if reason == reasonMissing {
		return ImportResult{}, nil
	}
	if reason != "" {
		return ImportResult{}, errcode.New(errcode.SSHImportInvalid, "line 0: "+reason)
	}
	im.files, im.stack = 1, []os.FileInfo{info}
	if !im.p.parseFile(data, 0) {
		last := im.p.issues[len(im.p.issues)-1]
		return ImportResult{}, errcode.New(errcode.SSHImportInvalid, "line "+strconv.Itoa(last.Line)+": "+last.Reason)
	}
	if err := ctx.Err(); err != nil {
		return ImportResult{}, errcode.Wrap(errcode.Canceled, "import ssh config", err)
	}
	return ImportResult{Candidates: im.p.cands, Issues: im.p.issues}, nil
}

// reasonMissing is internal: there is no ~/.ssh/config, which is not an error.
const reasonMissing = "missing"

// readMain reads ~/.ssh/config itself. When the file stays inside the
// resolved ~/.ssh (also when ~/.ssh is itself a link to a mounted or encrypted
// directory) it is opened through the root. Only when that fails because the
// config links out, as a dotfiles manager does, is it resolved and opened
// through a root on the user's home: the target must be a regular file under
// home. Include files never get this freedom.
func (im *importer) readMain(home, sshDir string) ([]byte, os.FileInfo, string) {
	f, err := im.root.OpenFile("config", os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err == nil {
		return im.readOpened(f)
	}
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil, reasonMissing
	}
	target, err := filepath.EvalSymlinks(filepath.Join(sshDir, "config"))
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil, reasonMissing
	}
	if err != nil {
		return nil, nil, ReasonUnreadable
	}
	realHome, err := filepath.EvalSymlinks(home)
	if err != nil {
		return nil, nil, ReasonUnreadable
	}
	rel, err := filepath.Rel(realHome, target)
	if err != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return nil, nil, ReasonMainOutsideHome
	}
	hr, err := os.OpenRoot(realHome)
	if err != nil {
		return nil, nil, ReasonUnreadable
	}
	defer func() {
		if closeErr := hr.Close(); closeErr != nil {
			im.log.Warn("close home directory failed")
		}
	}()
	hf, err := hr.OpenFile(rel, os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		return nil, nil, ReasonUnreadable
	}
	return im.readOpened(hf)
}

// readOpened closes f and refuses anything that is not a regular file or is
// over the size cap.
func (im *importer) readOpened(f *os.File) ([]byte, os.FileInfo, string) {
	defer im.closeFile(f)
	st, reason := regularInfo(f)
	if reason != "" {
		return nil, nil, reason
	}
	data, reason := readCapped(f)
	return data, st, reason
}

func regularInfo(f *os.File) (os.FileInfo, string) {
	st, err := f.Stat()
	if err != nil || !st.Mode().IsRegular() {
		return nil, ReasonNotRegular
	}
	if st.Size() > MaxConfigFileBytes {
		return nil, ReasonFileTooLarge
	}
	return st, ""
}

func readCapped(f *os.File) ([]byte, string) {
	data, err := io.ReadAll(io.LimitReader(f, MaxConfigFileBytes+1))
	if err != nil {
		return nil, ReasonUnreadable
	}
	if len(data) > MaxConfigFileBytes {
		return nil, ReasonFileTooLarge
	}
	return data, ""
}

// relativePattern turns an Include pattern into a slash path relative to
// ~/.ssh. It reports false, and the caller never globs, when the pattern
// points outside ~/.ssh.
func (im *importer) relativePattern(pat string) (string, bool) {
	if strings.HasPrefix(pat, "~/") {
		pat = filepath.Join(im.p.env.home, pat[2:])
	}
	if filepath.IsAbs(pat) {
		found := false
		for _, dir := range im.dirs {
			if rel, err := filepath.Rel(dir, pat); err == nil && !strings.HasPrefix(rel, "..") {
				pat, found = rel, true
				break
			}
		}
		if !found {
			return "", false
		}
	}
	rel := filepath.ToSlash(filepath.Clean(pat))
	return rel, fs.ValidPath(rel)
}

// budgetFS counts the directory operations a glob causes and stops it
// (fs.Glob swallows errors, so the caller reads exceeded) once the importer-wide
// maxGlobOps is spent or
// when the context ends.
type budgetFS struct {
	stopped  func() bool // reports a finished context
	inner    fs.FS
	ops      *int // the importer's budget, shared by every glob
	exceeded bool
}

var errGlobBudget = errors.New("glob budget exceeded")

// count charges one operation and reports whether the glob must stop.
func (b *budgetFS) count() error {
	*b.ops++
	if *b.ops > maxGlobOps || b.stopped() {
		b.exceeded = true
		return errGlobBudget
	}
	return nil
}

// Open is required by fs.FS. fs.Glob goes through Stat and ReadDir below,
// which never open a file's content: a FIFO in ~/.ssh must not block a glob.
func (b *budgetFS) Open(name string) (fs.File, error) {
	if err := b.count(); err != nil {
		return nil, err
	}
	f, err := b.inner.Open(name)
	if err != nil {
		return nil, fmt.Errorf("open in ssh directory: %w", err)
	}
	return f, nil
}

func (b *budgetFS) Stat(name string) (fs.FileInfo, error) {
	if err := b.count(); err != nil {
		return nil, err
	}
	st, err := fs.Stat(b.inner, name)
	if err != nil {
		return nil, fmt.Errorf("stat in ssh directory: %w", err)
	}
	return st, nil
}

func (b *budgetFS) ReadDir(name string) ([]fs.DirEntry, error) {
	if err := b.count(); err != nil {
		return nil, err
	}
	entries, err := fs.ReadDir(b.inner, name)
	if err != nil {
		return nil, fmt.Errorf("read ssh directory: %w", err)
	}
	return entries, nil
}

// followInclude resolves each Include pattern inside ~/.ssh and reads the
// files it matches.
func (im *importer) followInclude(ctx context.Context, file, line, depth int, patterns []string) {
	report := func(reason string) { im.report(file, line, reason) }
	for _, pat := range patterns {
		if ctx.Err() != nil {
			return
		}
		if im.globOps > maxGlobOps {
			// The budget is spent: skip the rest and say so.
			report(ReasonIncludeMatchLimit)
			return
		}
		rel, ok := im.relativePattern(pat)
		if !ok {
			report(ReasonIncludeOutside)
			continue
		}
		if strings.Count(rel, "/")+1 > MaxIncludePatternParts {
			report(ReasonIncludePatternDepth)
			continue
		}
		im.globPattern(ctx, file, line, depth, rel)
	}
}

// globPattern expands one in-bounds pattern under the shared budget and reads
// what it matches.
func (im *importer) globPattern(ctx context.Context, file, line, depth int, rel string) {
	bfs := &budgetFS{stopped: func() bool { return ctx.Err() != nil }, inner: im.root.FS(), ops: &im.globOps}
	matches, err := fs.Glob(bfs, rel)
	switch {
	case bfs.exceeded:
		im.report(file, line, ReasonIncludeMatchLimit)
	case err != nil:
		im.report(file, line, ReasonUnreadable)
	case len(matches) == 0 && im.linksOut(rel):
		im.report(file, line, ReasonIncludeNoMatch)
	case im.matches+len(matches) > MaxIncludeMatches:
		im.matches = MaxIncludeMatches
		im.report(file, line, ReasonIncludeMatchLimit)
	default:
		im.matches += len(matches)
		sort.Strings(matches)
		for _, m := range matches {
			im.includeOne(ctx, file, line, depth, m)
		}
	}
}

func (im *importer) report(file, line int, reason string) {
	saved := im.p.file
	im.p.file = file
	im.p.issue(line, reason)
	im.p.file = saved
}

// includeOne opens one matched file and parses it. The loop check comes before
// the file budget is charged, so a loop does not use up the budget.
func (im *importer) includeOne(ctx context.Context, file, line, depth int, rel string) {
	if ctx.Err() != nil {
		return
	}
	if depth+1 > MaxIncludeDepth {
		im.report(file, line, ReasonIncludeDepth)
		return
	}
	f, err := im.root.OpenFile(rel, os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		im.reportOpenFailure(file, line, rel)
		return
	}
	defer im.closeFile(f)
	st, reason := regularInfo(f)
	if reason != "" {
		im.report(file, line, reason)
		return
	}
	for _, seen := range im.stack {
		if os.SameFile(seen, st) {
			im.report(file, line, ReasonIncludeLoop)
			return
		}
	}
	if im.files >= MaxIncludeFiles {
		im.report(file, line, ReasonIncludeFileLimit)
		return
	}
	im.files++
	data, reason := readCapped(f)
	if reason != "" {
		im.report(file, line, reason)
		return
	}
	im.stack = append(im.stack, st)
	saved := im.p.file
	im.p.file = im.files - 1
	im.p.parseFile(data, depth+1)
	im.p.file = saved
	im.stack = im.stack[:len(im.stack)-1]
}

// reportOpenFailure says why a listed file could not be opened: a link that
// leaves ~/.ssh, or anything else.
func (im *importer) reportOpenFailure(file, line int, rel string) {
	if im.linksOut(rel) {
		im.report(file, line, ReasonIncludeOutside)
		return
	}
	im.report(file, line, ReasonUnreadable)
}

// The close helpers log only the fact: an error text would carry a path.
func (im *importer) closeFile(f *os.File) {
	if err := f.Close(); err != nil {
		im.log.Warn("close ssh config file failed")
	}
}

func (im *importer) closeRoot() {
	if err := im.root.Close(); err != nil {
		im.log.Warn("close ssh directory failed")
	}
}

// linksOut reports that a pattern's literal leading path goes through a
// symlink that cannot be followed because it leaves ~/.ssh, which is why the
// pattern matched nothing.
func (im *importer) linksOut(rel string) bool {
	prefix := ""
	for _, part := range strings.Split(rel, "/") {
		if strings.ContainsAny(part, "*?[\\") {
			return false
		}
		prefix = path.Join(prefix, part)
		lst, err := im.root.Lstat(prefix)
		if err != nil {
			return false
		}
		if lst.Mode()&fs.ModeSymlink != 0 {
			if _, statErr := im.root.Stat(prefix); statErr != nil {
				return true
			}
		}
	}
	return false
}
