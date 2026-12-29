package main

import (
	"fmt"
	"io/fs"
	"os"
	"path"
	"regexp"
	"strings"
	"testing"
)

// The core job tests the workspace of core/ (quality.TestCoreJobRunsTheRustCoreGates
// holds its command to --workspace), so a crate that is not a member is not tested.
func TestCoreJobRunsEveryRustCrate(t *testing.T) {
	t.Parallel()
	repo := os.DirFS("../..")
	workspace := coreFile(t, repo, "core/Cargo.toml")
	manifests, err := fs.Glob(repo, "core/crates/*/Cargo.toml")
	if err != nil || len(manifests) == 0 {
		t.Fatalf("no crate of core/ found: %v", err)
	}
	for _, manifest := range manifests {
		member := fmt.Sprintf("\n    %q,\n", strings.TrimPrefix(path.Dir(manifest), "core/"))
		if !strings.Contains(workspace, member) {
			t.Errorf("%s is not a member of the core workspace", path.Dir(manifest))
		}
		for _, off := range []string{"\ntest = false", "\nautotests = false", "\nrequired-features"} {
			if strings.Contains(coreFile(t, repo, manifest), off) {
				t.Errorf("%s leaves tests out with %q", manifest, strings.TrimSpace(off))
			}
		}
	}
}

// A file core/ reads outside itself has to select the core job when it changes.
func TestCoreJobRunsForWhatTheCoreReads(t *testing.T) {
	t.Parallel()
	repo := os.DirFS("../..")
	outside := regexp.MustCompile(`"(?:\.\./){3}((?:internal|cmd|pkg|desktop-gpui|proto)[\w./-]*)"`)
	read := 0
	err := fs.WalkDir(repo, "core/crates", func(file string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() || !strings.HasSuffix(file, ".rs") {
			return err
		}
		for _, found := range outside.FindAllStringSubmatch(coreFile(t, repo, file), -1) {
			read++
			// A file, or a directory with one in it.
			target := found[1]
			if info, statErr := fs.Stat(repo, target); statErr != nil {
				return fmt.Errorf("%s reads %s: %w", file, target, statErr)
			} else if info.IsDir() {
				target += "/a.proto"
			}
			if !isCoreInput(target) {
				t.Errorf("%s reads %s, whose change does not run the core job", file, found[1])
			}
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if read == 0 {
		t.Fatal("core/ reads nothing outside itself: the check looks for the wrong form")
	}
}

func coreFile(t *testing.T, repo fs.FS, file string) string {
	t.Helper()
	data, err := fs.ReadFile(repo, file)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}
