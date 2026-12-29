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
	members := regexp.MustCompile(`(?ms)^members = \[$(.*?)^\]`).FindStringSubmatch(workspace)
	if members == nil {
		t.Fatal("core/Cargo.toml has no members list")
	}
	off := regexp.MustCompile(`(?m)^\s*((?:test|autotests|harness)\s*=\s*false|required-features\b.*)`)
	for _, manifest := range manifests {
		member := fmt.Sprintf("\n    %q,\n", strings.TrimPrefix(path.Dir(manifest), "core/"))
		if !strings.Contains(members[1], member) {
			t.Errorf("%s is not a member of the core workspace", path.Dir(manifest))
		}
		for _, found := range off.FindAllStringSubmatch(coreFile(t, repo, manifest), -1) {
			// A test binary with a main of its own, which cargo test still runs.
			ownMain := path.Base(path.Dir(manifest)) == "claude" || path.Base(path.Dir(manifest)) == "snapshot"
			if !ownMain || !strings.HasPrefix(found[1], "harness") {
				t.Errorf("%s leaves tests out with %q", manifest, found[1])
			}
		}
	}
}

// A file core/ reads outside itself has to select the core job when it changes.
func TestCoreJobRunsForWhatTheCoreReads(t *testing.T) {
	t.Parallel()
	repo := os.DirFS("../..")
	found := map[string]bool{}
	err := fs.WalkDir(repo, "core/crates", func(file string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() || !strings.HasSuffix(file, ".rs") {
			return err
		}
		for _, target := range readOutsideCore(file, coreFile(t, repo, file)) {
			found[target] = true
			requireCoreInput(t, repo, file, target)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	// What core/ is known to read: one that is no longer found shows a form this check does
	// not see.
	for _, known := range []string{
		"desktop-gpui/crates/fugue-hostlink/testdata/effective_config_keys.tsv",
		"internal/storage/migrations",
		"internal/storage/migrations/0008_workspaces.sql",
		"internal/transcript/testdata/format_duration.json",
		"internal/vault/testdata/keyring-cheap.json",
		"internal/vendor/testdata/rust_vectors.json",
		"internal/vendoradapter/claude/testdata",
		"proto",
	} {
		if !found[known] {
			t.Errorf("the read of %s was not found", known)
		}
	}
}

// requireCoreInput reports a target whose change does not run the core job.
func requireCoreInput(t *testing.T, repo fs.FS, file, target string) {
	t.Helper()
	info, err := fs.Stat(repo, target)
	if err != nil {
		t.Errorf("%s reads %s: %v", file, target, err)
		return
	}
	// A file, or a directory with one in it.
	input := target
	if info.IsDir() {
		input += "/a.proto"
	}
	if !isCoreInput(input) {
		t.Errorf("%s reads %s, whose change does not run the core job", file, target)
	}
}

// readOutsideCore gives the paths, from the root of the repository, that the Rust file of a
// crate names outside core/. A path that goes three or more directories up, with a name after them or without one, is resolved from
// the crate where it is joined to the manifest directory (a build script runs there), and from
// the file otherwise, as include_str! and include_bytes! resolve it.
func readOutsideCore(file, source string) []string {
	up := regexp.MustCompile(`"(\$CARGO_MANIFEST_DIR/|/)?((?:\.\./){2,}\.\.(?:/[\w./-]*)?)"`)
	crate := strings.Join(strings.Split(file, "/")[:3], "/")
	var targets []string
	for line := range strings.Lines(source) {
		for _, match := range up.FindAllStringSubmatch(line, -1) {
			from := path.Dir(file)
			if match[1] != "" || path.Base(file) == "build.rs" ||
				strings.Contains(line, "CARGO_MANIFEST_DIR") || strings.Contains(line, "manifest_dir") {
				from = crate
			}
			if target := path.Join(from, match[2]); !strings.HasPrefix(target, "core/") {
				targets = append(targets, target)
			}
		}
	}
	return targets
}

func coreFile(t *testing.T, repo fs.FS, file string) string {
	t.Helper()
	data, err := fs.ReadFile(repo, file)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}
