package arch

import (
	"fmt"
	"regexp"
	"slices"
	"strings"
)

// A patched crate (FUG-702). Cargo only warns when a `[patch]` entry no longer fits the version in use, builds with
// the published crate and records the entry as unused in Cargo.lock. The fix in the fork is then gone without a
// failure, so the lock must show every patch in use.

var gpuiFullCommit = regexp.MustCompile(`^[0-9a-f]{40}$`)

// gpuiLockSources lists the sources of each package name in a parsed Cargo.lock.
func gpuiLockSources(lock map[string]any) map[string][]string {
	sources := map[string][]string{}
	packages, ok := lock["package"].([]any)
	if !ok {
		return sources
	}
	for _, p := range packages {
		if pkg, ok := p.(map[string]any); ok {
			name := tomlString(pkg, "name")
			sources[name] = append(sources[name], tomlString(pkg, "source"))
		}
	}
	return sources
}

func gpuiPatchViolations(r repo) ([]string, error) {
	const lockFile = gpuiRoot + "/Cargo.lock"
	manifest, err := parseToml(r, gpuiRoot+"/Cargo.toml")
	if err != nil {
		return nil, err
	}
	patches := tomlTable(tomlTable(manifest, "patch"), "crates-io")
	if len(patches) == 0 {
		return nil, nil
	}
	lock, err := parseToml(r, lockFile)
	if err != nil {
		return nil, err
	}

	var out []string
	if _, unused := tomlTable(lock, "patch")["unused"]; unused {
		out = append(out, lockFile+": a [[patch.unused]] entry, so a patch of Cargo.toml is not used")
	}
	sources := gpuiLockSources(lock)
	for name := range patches {
		patch := tomlTable(patches, name)
		git, rev := tomlString(patch, "git"), tomlString(patch, "rev")
		if git == "" || !gpuiFullCommit.MatchString(rev) {
			out = append(out, fmt.Sprintf("%s/Cargo.toml: the patch of %s must name a git repository and a full commit id", gpuiRoot, name))
			continue
		}
		want := "git+" + git + "?rev=" + rev + "#" + rev
		if got := sources[name]; len(got) != 1 || got[0] != want {
			out = append(out, fmt.Sprintf("%s: %s must come from the patch alone, got %q", lockFile, name, strings.Join(got, ", ")))
		}
	}
	slices.Sort(out)
	return out, nil
}
