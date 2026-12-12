package snapshot

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"path/filepath"
	"strconv"
	"strings"
)

// ErrBatchOutput reports `git cat-file` output that does not match the request.
var ErrBatchOutput = errors.New("snapshot: unexpected cat-file output")

// Blob is one file as a tree records it. Missing means the tree has no such
// file; TooLarge means it is over the cap and its bytes were not read.
type Blob struct {
	Content  []byte
	Missing  bool
	TooLarge bool
}

// FileContents reads many files of tree with two git processes: one for the
// sizes, one for the bytes of the files within maxBytes (when positive). It
// serves the File | Diff baseline, which would otherwise cost two processes per
// file. A path git cannot name on one line (a newline in it) is reported
// missing. The result holds an entry for every requested path.
func (r *Repo) FileContents(ctx context.Context, tree string, paths []string, maxBytes int64) (map[string]Blob, error) {
	if tree == "" {
		return nil, ErrTreeMissing
	}
	out := make(map[string]Blob, len(paths))
	specs, named := blobSpecs(tree, paths, out)
	if len(specs) == 0 {
		return out, nil
	}
	checked, err := r.git(ctx, specInput(specs), "cat-file", "--batch-check")
	if err != nil {
		return nil, err
	}
	readSpecs, readPaths, err := withinCap(string(checked), specs, named, maxBytes, out)
	if err != nil || len(readSpecs) == 0 {
		return out, err
	}
	raw, err := r.git(ctx, specInput(readSpecs), "cat-file", "--batch")
	if err != nil {
		return nil, err
	}
	return out, parseBatch(raw, readPaths, out)
}

func specInput(specs []string) []byte { return []byte(strings.Join(specs, "\n") + "\n") }

// blobSpecs names the requested paths as `tree:path` for git; a path git cannot
// name is recorded missing in out.
func blobSpecs(tree string, paths []string, out map[string]Blob) (specs, named []string) {
	for _, p := range paths {
		clean := filepath.ToSlash(filepath.Clean(p))
		if clean == "." || strings.HasPrefix(clean, "../") || strings.ContainsAny(clean, "\n\x00") {
			out[p] = Blob{Missing: true}
			continue
		}
		specs = append(specs, tree+":"+clean)
		named = append(named, p)
	}
	return specs, named
}

// withinCap reads the `--batch-check` answer: files that are missing or over the
// cap are recorded in out, the rest are returned to be read.
func withinCap(checked string, specs, named []string, maxBytes int64, out map[string]Blob) (readSpecs, readPaths []string, err error) {
	lines := strings.Split(strings.TrimSuffix(checked, "\n"), "\n")
	if len(lines) != len(specs) {
		return nil, nil, fmt.Errorf("%w: %d lines for %d paths", ErrBatchOutput, len(lines), len(specs))
	}
	for i, line := range lines {
		fields := strings.Fields(line)
		if strings.HasSuffix(line, " missing") || len(fields) != 3 || fields[1] != "blob" {
			out[named[i]] = Blob{Missing: true}
			continue
		}
		size, parseErr := strconv.ParseInt(fields[2], 10, 64)
		if parseErr != nil {
			return nil, nil, fmt.Errorf("%w: %w", ErrBatchOutput, parseErr)
		}
		if maxBytes > 0 && size > maxBytes {
			out[named[i]] = Blob{TooLarge: true}
			continue
		}
		readSpecs = append(readSpecs, specs[i])
		readPaths = append(readPaths, named[i])
	}
	return readSpecs, readPaths, nil
}

// parseBatch reads `cat-file --batch` output into out: one "<oid> <type> <size>"
// header and the content, then a newline, for each requested object in order.
func parseBatch(raw []byte, paths []string, out map[string]Blob) error {
	rest := raw
	for _, p := range paths {
		nl := bytes.IndexByte(rest, '\n')
		if nl < 0 {
			return fmt.Errorf("%w: output ended early", ErrBatchOutput)
		}
		fields := strings.Fields(string(rest[:nl]))
		rest = rest[nl+1:]
		if len(fields) != 3 {
			out[p] = Blob{Missing: true}
			continue
		}
		size, err := strconv.Atoi(fields[2])
		if err != nil || size < 0 || size+1 > len(rest) {
			return fmt.Errorf("%w: malformed object", ErrBatchOutput)
		}
		out[p] = Blob{Content: append([]byte(nil), rest[:size]...)}
		rest = rest[size+1:]
	}
	return nil
}
