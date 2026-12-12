package sshconn

import (
	"context"
	"errors"
	"io"
	"io/fs"
	"log/slog"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// importer reads <home>/.ssh/config and the files it includes.
type importer struct {
	p      parser
	sshDir string // symlink-resolved
	files  int
	stack  map[string]bool
}

// ImportConfig reads home/.ssh/config only. Include lines are followed for
// files that resolve, after symlinks, to a regular file under home/.ssh, at
// most 8 files and depth 3. A missing file is an empty result. A main file
// that is too large or has an over-long line is refused with the line number
// and a reason code in the error message.
func ImportConfig(ctx context.Context, home, localUser string) (ImportResult, error) {
	if home == "" {
		return ImportResult{}, errcode.New(errcode.Unavailable, "the home directory is unknown")
	}
	if err := ctx.Err(); err != nil {
		return ImportResult{}, errcode.Wrap(errcode.Canceled, "import ssh config", err)
	}
	sshDir, err := filepath.EvalSymlinks(filepath.Join(home, ".ssh"))
	if errors.Is(err, fs.ErrNotExist) {
		return ImportResult{}, nil
	}
	if err != nil {
		return ImportResult{}, errcode.New(errcode.SSHImportInvalid, "line 0: "+ReasonUnreadable)
	}
	im := &importer{sshDir: sshDir, stack: map[string]bool{}}
	im.p = parser{env: parseEnv{home: home, user: localUser}}
	im.p.include = im.followInclude
	main := filepath.Join(sshDir, "config")
	data, reason := im.readFile(main)
	switch reason {
	case "":
	case ReasonUnreadable:
		if _, statErr := os.Lstat(main); errors.Is(statErr, fs.ErrNotExist) {
			return ImportResult{}, nil
		}
		return ImportResult{}, errcode.New(errcode.SSHImportInvalid, "line 0: "+reason)
	default:
		return ImportResult{}, errcode.New(errcode.SSHImportInvalid, "line 0: "+reason)
	}
	im.files, im.stack[main] = 1, true
	if !im.p.parseFile(data, 0) {
		last := im.p.issues[len(im.p.issues)-1]
		return ImportResult{}, errcode.New(errcode.SSHImportInvalid, "line "+strconv.Itoa(last.Line)+": "+last.Reason)
	}
	return ImportResult{Candidates: im.p.cands, Issues: im.p.issues}, nil
}

// readFile reads a regular file of at most MaxConfigFileBytes.
func (im *importer) readFile(path string) ([]byte, string) {
	f, err := os.Open(filepath.Clean(path))
	if err != nil {
		return nil, ReasonUnreadable
	}
	defer closeFile(f)
	st, err := f.Stat()
	if err != nil || !st.Mode().IsRegular() {
		return nil, ReasonNotRegular
	}
	if st.Size() > MaxConfigFileBytes {
		return nil, ReasonFileTooLarge
	}
	data, err := io.ReadAll(io.LimitReader(f, MaxConfigFileBytes+1))
	if err != nil {
		return nil, ReasonUnreadable
	}
	if len(data) > MaxConfigFileBytes {
		return nil, ReasonFileTooLarge
	}
	return data, ""
}

func within(dir, path string) bool {
	rel, err := filepath.Rel(dir, path)
	return err == nil && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) && !filepath.IsAbs(rel)
}

// followInclude resolves each Include pattern and reads the files that stay
// under ~/.ssh after symlink resolution.
func (im *importer) followInclude(file, line, depth int, patterns []string) {
	for _, pat := range patterns {
		if strings.HasPrefix(pat, "~/") {
			pat = filepath.Join(im.p.env.home, pat[2:])
		} else if !filepath.IsAbs(pat) {
			pat = filepath.Join(im.sshDir, pat)
		}
		matches, err := filepath.Glob(pat)
		if err != nil {
			im.p.file = file
			im.p.issue(line, ReasonUnreadable)
			continue
		}
		sort.Strings(matches)
		for _, m := range matches {
			im.includeOne(file, line, depth, m)
		}
	}
}

func (im *importer) includeOne(file, line, depth int, path string) {
	report := func(reason string) {
		saved := im.p.file
		im.p.file = file
		im.p.issue(line, reason)
		im.p.file = saved
	}
	real, err := filepath.EvalSymlinks(path)
	if err != nil || !within(im.sshDir, real) {
		report(ReasonIncludeOutside)
		return
	}
	if depth+1 > MaxIncludeDepth {
		report(ReasonIncludeDepth)
		return
	}
	if im.stack[real] {
		report(ReasonIncludeLoop)
		return
	}
	if im.files >= MaxIncludeFiles {
		report(ReasonIncludeFileLimit)
		return
	}
	im.files++
	data, reason := im.readFile(real)
	if reason != "" {
		report(reason)
		return
	}
	im.stack[real] = true
	saved := im.p.file
	im.p.file = im.files - 1
	im.p.parseFile(data, depth+1)
	im.p.file = saved
	delete(im.stack, real)
}

func closeFile(f *os.File) {
	// Only the fact: the error text would carry a path.
	if err := f.Close(); err != nil {
		slog.Warn("close ssh config file failed")
	}
}
