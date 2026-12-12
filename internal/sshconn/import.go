package sshconn

import (
	"context"
	"errors"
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

// importer reads <home>/.ssh/config and the files it includes through an
// os.Root on ~/.ssh: every open is confined to that directory by the kernel
// interface, so a symlink swapped in after a check cannot lead out of it.
type importer struct {
	p     parser
	log   *slog.Logger
	root  *os.Root
	dirs  []string // the ~/.ssh spellings an absolute pattern may use
	files int
	stack []os.FileInfo
}

// ImportConfig reads home/.ssh/config only. Include lines are followed for
// files that stay inside home/.ssh (symlinks included), at most 8 files and
// depth 3. A missing file is an empty result. A main file that is too large
// or has an over-long line is refused with the line number and a reason code
// in the error message.
func ImportConfig(ctx context.Context, log *slog.Logger, home, localUser string) (ImportResult, error) {
	if home == "" {
		return ImportResult{}, errcode.New(errcode.Unavailable, "the home directory is unknown")
	}
	if err := ctx.Err(); err != nil {
		return ImportResult{}, errcode.Wrap(errcode.Canceled, "import ssh config", err)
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
	im.p.include = im.followInclude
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
	return ImportResult{Candidates: im.p.cands, Issues: im.p.issues}, nil
}

// reasonMissing is internal: there is no ~/.ssh/config, which is not an error.
const reasonMissing = "missing"

// readMain reads ~/.ssh/config itself. It may be a symlink into a dotfiles
// repository (stow and similar tools do that), so it is resolved and opened
// outside the root; the target must be a regular file under the user's home.
// Include files never get this freedom.
func (im *importer) readMain(home, sshDir string) ([]byte, os.FileInfo, string) {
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
	if rel, relErr := filepath.Rel(realHome, target); relErr != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return nil, nil, ReasonIncludeOutside
	}
	f, err := os.OpenFile(filepath.Clean(target), os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		return nil, nil, ReasonUnreadable
	}
	return im.readOpened(f)
}

// readFile reads an included regular file of at most MaxConfigFileBytes from
// inside the root. It opens with O_NONBLOCK so a FIFO cannot block the host.
func (im *importer) readFile(rel string) ([]byte, os.FileInfo, string) {
	f, err := im.root.OpenFile(rel, os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		if strings.Contains(err.Error(), "escapes from parent") {
			return nil, nil, ReasonIncludeOutside
		}
		return nil, nil, ReasonUnreadable
	}
	return im.readOpened(f)
}

// readOpened closes f and refuses anything that is not a regular file or is
// over the size cap.
func (im *importer) readOpened(f *os.File) ([]byte, os.FileInfo, string) {
	defer im.closeFile(f)
	st, err := f.Stat()
	if err != nil || !st.Mode().IsRegular() {
		return nil, nil, ReasonNotRegular
	}
	if st.Size() > MaxConfigFileBytes {
		return nil, nil, ReasonFileTooLarge
	}
	data, err := io.ReadAll(io.LimitReader(f, MaxConfigFileBytes+1))
	if err != nil {
		return nil, nil, ReasonUnreadable
	}
	if len(data) > MaxConfigFileBytes {
		return nil, nil, ReasonFileTooLarge
	}
	return data, st, ""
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

// followInclude resolves each Include pattern inside ~/.ssh and reads the
// files it matches.
func (im *importer) followInclude(file, line, depth int, patterns []string) {
	report := func(reason string) { im.report(file, line, reason) }
	for _, pat := range patterns {
		rel, ok := im.relativePattern(pat)
		if !ok {
			report(ReasonIncludeOutside)
			continue
		}
		matches, err := fs.Glob(im.root.FS(), rel)
		if err != nil {
			report(ReasonUnreadable)
			continue
		}
		if len(matches) == 0 && im.linksOut(rel) {
			report(ReasonIncludeNoMatch)
			continue
		}
		sort.Strings(matches)
		for _, m := range matches {
			im.includeOne(file, line, depth, m)
		}
	}
}

func (im *importer) report(file, line int, reason string) {
	saved := im.p.file
	im.p.file = file
	im.p.issue(line, reason)
	im.p.file = saved
}

func (im *importer) includeOne(file, line, depth int, rel string) {
	if depth+1 > MaxIncludeDepth {
		im.report(file, line, ReasonIncludeDepth)
		return
	}
	if im.files >= MaxIncludeFiles {
		im.report(file, line, ReasonIncludeFileLimit)
		return
	}
	im.files++
	data, info, reason := im.readFile(rel)
	if reason != "" {
		im.report(file, line, reason)
		return
	}
	for _, seen := range im.stack {
		if os.SameFile(seen, info) {
			im.report(file, line, ReasonIncludeLoop)
			return
		}
	}
	im.stack = append(im.stack, info)
	saved := im.p.file
	im.p.file = im.files - 1
	im.p.parseFile(data, depth+1)
	im.p.file = saved
	im.stack = im.stack[:len(im.stack)-1]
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
