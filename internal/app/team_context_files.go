package app

// Context file staging (FUG-229): validating the files a proposal lists and
// copying them into a task worktree. The rules and the limits live in
// team_base.go; this file does the file system work.

import (
	"context"
	"errors"
	"io"
	"io/fs"
	"log/slog"
	"os"
	"path"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/gitops"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// contextSource is one validated context file: its path under the context
// directory and the resolved file it is read from.
type contextSource struct {
	rel  string
	abs  string
	size int64
}

// resolveContextSources resolves every listed file inside the worktree of the
// base branch (the repository directory when base is empty). A path that
// resolves, symlinks followed, outside that worktree or into its .git, a
// missing file, a directory, a device and any size over the caps are refused.
func resolveContextSources(ctx context.Context, git *gitops.Manager, repoDir, base string, files []string) ([]contextSource, error) {
	baseTree := repoDir
	if base != "" {
		tree, err := git.BranchWorktree(ctx, repoDir, base)
		if err != nil {
			return nil, boundaryError("find the base worktree", err)
		}
		if tree == "" {
			return nil, baseError(codeContextNoTree, "context_files are read from the base worktree, and the base branch is not checked out in any worktree")
		}
		baseTree = tree
	}
	canon, err := filepath.EvalSymlinks(baseTree)
	if err != nil {
		return nil, baseError(codeContextNoTree, "the base worktree cannot be read")
	}
	out := make([]contextSource, 0, len(files))
	var total int64
	for _, file := range files {
		src, srcErr := resolveContextFile(canon, file)
		if srcErr != nil {
			return nil, srcErr
		}
		if total += src.size; total > maxContextTotalBytes {
			return nil, baseError(codeContextTotalSize, "the context files together exceed "+strconv.Itoa(maxContextTotalBytes>>10)+" KiB")
		}
		out = append(out, src)
	}
	return out, nil
}

// resolveContextFile resolves one path under the canonical base worktree.
func resolveContextFile(canon, file string) (contextSource, error) {
	resolved, err := filepath.EvalSymlinks(filepath.Join(canon, filepath.FromSlash(file)))
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return contextSource{}, baseError(codeContextMissing, "a context file does not exist in the base worktree")
		}
		return contextSource{}, baseError(codeContextPath, "a context file cannot be resolved")
	}
	rel, err := filepath.Rel(canon, resolved)
	if err != nil || rel == "." || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) ||
		rel == ".git" || strings.HasPrefix(rel, ".git"+string(filepath.Separator)) {
		return contextSource{}, baseError(codeContextOutside, "a context file resolves outside the base worktree")
	}
	info, err := os.Stat(resolved)
	if err != nil {
		return contextSource{}, baseError(codeContextMissing, "a context file does not exist in the base worktree")
	}
	if !info.Mode().IsRegular() {
		return contextSource{}, baseError(codeContextNotFile, "a context file must be a regular file, not a directory or a device")
	}
	if info.Size() > maxContextFileBytes {
		return contextSource{}, baseError(codeContextFileSize, "a context file exceeds "+strconv.Itoa(maxContextFileBytes>>10)+" KiB")
	}
	return contextSource{rel: file, abs: resolved, size: info.Size()}, nil
}

// stageContextFiles copies the plan's context files into the task worktree
// under .fugue/context/, with private permissions, and ignores that directory
// so it never reaches a commit or a diff. It re-validates every file against
// the base worktree as it is now, and writes only through an os.Root on the
// task worktree, never through a symlink. It returns the paths copied.
func stageContextFiles(ctx context.Context, git *gitops.Manager, repoDir string, plan teamBasePlan, taskTree string) ([]string, error) {
	if len(plan.ContextFiles) == 0 {
		return nil, nil
	}
	if err := validateContextShapes(plan.ContextFiles); err != nil {
		return nil, err
	}
	sources, err := resolveContextSources(ctx, git, repoDir, plan.Base, plan.ContextFiles)
	if err != nil {
		return nil, err
	}
	root, err := os.OpenRoot(taskTree)
	if err != nil {
		return nil, errcode.Wrap(errcode.FailedPrecondition, "open the task worktree", err)
	}
	defer closeLogged(ctx, root, "the task worktree root")
	if err := makeContextDir(root); err != nil {
		return nil, err
	}
	if err := writeContextFile(root, path.Join(contextDirName, contextIgnoreName), strings.NewReader(contextIgnoreBody), int64(len(contextIgnoreBody))); err != nil {
		return nil, err
	}
	copied := make([]string, 0, len(sources))
	for i := range sources {
		if err := copyContextSource(ctx, root, &sources[i]); err != nil {
			return nil, err
		}
		copied = append(copied, sources[i].rel)
	}
	return copied, nil
}

// makeContextDir creates .fugue/context in the worktree. A .fugue that is not
// a real directory (a symlink in the repository, say) or a context directory
// that already exists is refused: the host never writes through either.
func makeContextDir(root *os.Root) error {
	const parent = ".fugue"
	info, err := root.Lstat(parent)
	switch {
	case errors.Is(err, fs.ErrNotExist):
		if mkErr := root.Mkdir(parent, contextDirMode); mkErr != nil {
			return errcode.Wrap(errcode.FailedPrecondition, "create the context parent", mkErr)
		}
	case err != nil:
		return errcode.Wrap(errcode.FailedPrecondition, "inspect the context parent", err)
	case !info.IsDir():
		return errcode.New(errcode.FailedPrecondition, "the context parent is not a real directory")
	}
	if mkErr := root.Mkdir(contextDirName, contextDirMode); mkErr != nil {
		return errcode.Wrap(errcode.FailedPrecondition, "create the context directory", mkErr)
	}
	return nil
}

// copyContextSource copies one validated file, creating its directories under
// the context directory.
func copyContextSource(ctx context.Context, root *os.Root, src *contextSource) error {
	dest := path.Join(contextDirName, src.rel)
	if err := makeContextParents(root, path.Dir(dest)); err != nil {
		return err
	}
	in, err := os.Open(src.abs)
	if err != nil {
		return errcode.Wrap(errcode.FailedPrecondition, "open a context file", err)
	}
	defer closeLogged(ctx, in, "a context file")
	info, err := in.Stat()
	if err != nil || !info.Mode().IsRegular() || info.Size() > maxContextFileBytes {
		return errcode.New(errcode.FailedPrecondition, "a context file changed while it was copied")
	}
	return writeContextFile(root, dest, in, maxContextFileBytes)
}

// makeContextParents creates the directories of dir below the context
// directory. The context directory is new, so every directory here is one this
// call makes; nothing existing is followed.
func makeContextParents(root *os.Root, dir string) error {
	rel, ok := strings.CutPrefix(dir, contextDirName)
	if !ok {
		return errcode.New(errcode.Internal, "a context destination left the context directory")
	}
	current := contextDirName
	for seg := range strings.SplitSeq(strings.Trim(rel, "/"), "/") {
		if seg == "" {
			continue
		}
		current = path.Join(current, seg)
		if err := root.Mkdir(current, contextDirMode); err != nil && !errors.Is(err, fs.ErrExist) {
			return errcode.Wrap(errcode.FailedPrecondition, "create a context directory", err)
		}
	}
	return nil
}

// writeContextFile creates dest exclusively, so an existing entry of any kind,
// a symlink included, is refused, and copies at most limit bytes into it.
func writeContextFile(root *os.Root, dest string, in io.Reader, limit int64) error {
	out, err := root.OpenFile(dest, os.O_WRONLY|os.O_CREATE|os.O_EXCL, contextFileMode)
	if err != nil {
		return errcode.Wrap(errcode.FailedPrecondition, "create a context file", err)
	}
	n, copyErr := io.Copy(out, io.LimitReader(in, limit+1))
	closeErr := out.Close()
	switch {
	case copyErr != nil:
		return errcode.Wrap(errcode.FailedPrecondition, "copy a context file", copyErr)
	case n > limit:
		return errcode.New(errcode.FailedPrecondition, "a context file grew while it was copied")
	case closeErr != nil:
		return errcode.Wrap(errcode.FailedPrecondition, "close a context file", closeErr)
	}
	return nil
}

// closeLogged closes c; a failed close of a read handle or a directory root
// loses nothing, so it is logged by code only.
func closeLogged(ctx context.Context, c io.Closer, what string) {
	if err := c.Close(); err != nil {
		slog.WarnContext(ctx, "closing a context staging handle failed", "handle", what, "error_code", string(errcode.CodeOf(err)))
	}
}
