package arch

import (
	"path"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// Lightweight Rust perf, safety, and naming rules for the core/ workspace (FUG-598).
// Kept separate from core_rust_test.go so every Go file stays under the 500-line cap.

var (
	coreThreadSleep = regexp.MustCompile(`\bthread::sleep\s*\(`)
	corePanicMacro  = regexp.MustCompile(`\bpanic!\s*\(`)
	corePrintMacro  = regexp.MustCompile(`\b(e?print(?:ln)?)!\s*\(`)
	coreCrateDirFmt = regexp.MustCompile(`^[a-z][a-z0-9-]*$`)
	coreRustFileFmt = regexp.MustCompile(`^[a-z][a-z0-9_]*\.rs$`)
	coreRandomImpl  = regexp.MustCompile(`\bimpl\b[^{;]*\bRandom\s+for\b`)
	coreOSRandom    = regexp.MustCompile(`^\s*impl Random for OsRandom \{`)
)

const (
	coreHostdMain      = coreCratesDir + coreHostd + "/src/main.rs"
	coreReleaseProfile = "[profile.release]"
	coreRandomHome     = coreCratesDir + corePlatform + "/src/ids.rs"
)

func coreWantedPerfLints() []gpuiWantedLint {
	return []gpuiWantedLint{
		{clippyTable, "await_holding_lock", denyLevel},
		{clippyTable, "redundant_clone", denyLevel},
		{clippyTable, "needless_collect", denyLevel},
		{clippyTable, "large_futures", "warn"},
		{clippyTable, "cloned_instead_of_copied", "warn"},
	}
}

// coreRustPerfLintViolations checks the 5 perf/async clippy lints and [profile.release] in core/Cargo.toml.
func coreRustPerfLintViolations(r repo) ([]string, error) {
	root, err := parseToml(r, coreRoot+"/Cargo.toml")
	if err != nil {
		return nil, err
	}
	var out []string
	clippy := tomlTable(tomlTable(tomlTable(root, "workspace"), "lints"), clippyTable)
	manifest := coreRoot + "/Cargo.toml: "
	for _, w := range coreWantedPerfLints() {
		if got := lintLevel(clippy[w.lint]); got != w.level {
			out = append(out, manifest+"[workspace.lints.clippy] "+w.lint+" is "+strconv.Quote(got)+", want "+strconv.Quote(w.level))
		}
	}
	release := tomlTable(tomlTable(root, "profile"), "release")
	if got := tomlString(release, "lto"); got != "thin" {
		out = append(out, manifest+coreReleaseProfile+" lto is "+strconv.Quote(got)+", want \"thin\"")
	}
	if strip, ok := release["strip"].(bool); !ok || !strip {
		out = append(out, manifest+coreReleaseProfile+" strip must be true")
	}
	slices.Sort(out)
	return out, nil
}

func coreFileHygieneProblems(file, src string) []string {
	isBuildRS := path.Base(file) == "build.rs"
	isHostdMain := file == coreHostdMain
	scope := coreTestScope{isTestFile: strings.Contains(file, "/tests/")}
	var out []string
	for i, raw := range strings.Split(src, "\n") {
		code := gpuiCodeOnly(raw)
		if scope.step(code) {
			continue
		}
		where := file + ":" + strconv.Itoa(i+1) + ": "
		if coreThreadSleep.MatchString(code) {
			out = append(out, where+"thread::sleep( is forbidden in production code")
		}
		if !isBuildRS && corePanicMacro.MatchString(code) {
			out = append(out, where+"panic!( is forbidden in production code")
		}
		if !isBuildRS && !isHostdMain && corePrintMacro.MatchString(code) {
			out = append(out, where+"print!/println!/eprint!/eprintln! is forbidden in library crates")
		}
	}
	return out
}

// coreRustHygieneViolations forbids thread::sleep, panic!, and library println!/eprintln! outside tests.
func coreRustHygieneViolations(r repo) ([]string, error) {
	files, err := coreRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		out = append(out, coreFileHygieneProblems(f, src)...)
	}
	slices.Sort(out)
	return out, nil
}

func coreCrateNamingProblems(c gpuiCrate) []string {
	var out []string
	manifest := coreCratesDir + c.id + "/Cargo.toml: "
	for _, seg := range strings.Split(c.id, "/") {
		switch {
		case strings.HasPrefix(seg, "fugue-"):
			out = append(out, manifest+"crate directory segment "+strconv.Quote(seg)+" must not start with fugue-")
		case !coreCrateDirFmt.MatchString(seg):
			out = append(out, manifest+"crate directory "+strconv.Quote(c.id)+" must be lowercase kebab-case")
		}
	}
	if len(out) == 0 {
		want := "fugue-" + path.Base(c.id)
		if c.name != want {
			out = append(out, manifest+"package name is "+strconv.Quote(c.name)+", want "+strconv.Quote(want))
		}
	}
	return out
}

// coreRustNamingViolations enforces kebab-case crate dirs, fugue-<dir> package names, and snake_case .rs files.
func coreRustNamingViolations(r repo) ([]string, error) {
	crates, err := coreCrates(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, c := range crates {
		out = append(out, coreCrateNamingProblems(c)...)
	}
	files, err := coreRustFiles(r)
	if err != nil {
		return nil, err
	}
	for _, f := range files {
		rel, ok := strings.CutPrefix(f, coreCratesDir)
		if !ok || !strings.Contains(rel, "/src/") {
			continue
		}
		base := path.Base(f)
		if !coreRustFileFmt.MatchString(base) {
			out = append(out, f+": Rust source filename "+strconv.Quote(base)+" must be lowercase snake_case.rs")
		}
	}
	slices.Sort(out)
	return out, nil
}

// coreRustRandomViolations keeps the implementations of the Random port in the
// platform crate outside tests: a nonce source that repeats breaks the cipher,
// so production has the operating system's source only.
func coreRustRandomViolations(r repo) ([]string, error) {
	files, err := coreRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		scope := coreTestScope{isTestFile: strings.Contains(f, "/tests/")}
		for i, raw := range strings.Split(src, "\n") {
			code := gpuiCodeOnly(raw)
			if scope.step(code) || !coreRandomImpl.MatchString(code) {
				continue
			}
			if f == coreRandomHome && coreOSRandom.MatchString(code) {
				continue
			}
			out = append(out, f+":"+strconv.Itoa(i+1)+": impl Random other than OsRandom's in "+coreRandomHome)
		}
	}
	slices.Sort(out)
	return out, nil
}

func coreRustHygieneRules() []gpuiRule {
	return []gpuiRule{
		{"perf lints and release profile", coreRustPerfLintViolations, "core-rust-perf-lints-bad", []string{
			"core/Cargo.toml: [workspace.lints.clippy] await_holding_lock is \"\", want \"deny\"",
			"core/Cargo.toml: [workspace.lints.clippy] redundant_clone is \"warn\", want \"deny\"",
			"core/Cargo.toml: [workspace.lints.clippy] needless_collect is \"\", want \"deny\"",
			"core/Cargo.toml: [workspace.lints.clippy] large_futures is \"\", want \"warn\"",
			"core/Cargo.toml: [workspace.lints.clippy] cloned_instead_of_copied is \"\", want \"warn\"",
			"core/Cargo.toml: [profile.release] lto is \"fat\", want \"thin\"",
			"core/Cargo.toml: [profile.release] strip must be true",
		}},
		{"production hygiene", coreRustHygieneViolations, "core-rust-hygiene-bad", []string{
			"core/crates/rpc/src/lib.rs:2: thread::sleep( is forbidden in production code",
			"core/crates/rpc/src/lib.rs:3: panic!( is forbidden in production code",
			"core/crates/rpc/src/lib.rs:4: print!/println!/eprint!/eprintln! is forbidden in library crates",
			"core/crates/rpc/src/lib.rs:5: print!/println!/eprint!/eprintln! is forbidden in library crates",
			"core/crates/rpc/src/lib.rs:6: print!/println!/eprint!/eprintln! is forbidden in library crates",
			"core/crates/rpc/src/lib.rs:21: panic!( is forbidden in production code",
		}},
		{"random sources", coreRustRandomViolations, "core-rust-random-bad", []string{
			"core/crates/crypto/src/lib.rs:2: impl Random other than OsRandom's in core/crates/platform/src/ids.rs",
			"core/crates/crypto/src/lib.rs:4: impl Random other than OsRandom's in core/crates/platform/src/ids.rs",
			"core/crates/platform/src/ids.rs:3: impl Random other than OsRandom's in core/crates/platform/src/ids.rs",
		}},
		{"children", coreRustSpawnViolations, "core-rust-spawn-bad", []string{
			"core/crates/process/src/spawn.rs:2: a child is made by nofile::command, not Command::new outside core/crates/platform/src/nofile.rs",
			"core/crates/process/src/spawn.rs:3: a child is made by nofile::command, not Command::new outside core/crates/platform/src/nofile.rs",
			"core/crates/process/src/spawn.rs:4: a child is made by nofile::command, not Command::new outside core/crates/platform/src/nofile.rs",
			"core/crates/process/src/spawn.rs:5: a child is made by nofile::command, not Command::new outside core/crates/platform/src/nofile.rs",
			"core/crates/process/src/spawn.rs:9: a child is made by nofile::command, not Command::new outside core/crates/platform/src/nofile.rs",
			"core/crates/process/src/spawn.rs:10: a child is made by nofile::command, not Command::new outside core/crates/platform/src/nofile.rs",
		}},
		{"naming", coreRustNamingViolations, "core-rust-naming-bad", []string{
			"core/crates/Bad_Dir/Cargo.toml: crate directory \"Bad_Dir\" must be lowercase kebab-case",
			"core/crates/rpc/Cargo.toml: package name is \"wrong-pkg\", want \"fugue-rpc\"",
			"core/crates/rpc/src/BadFile.rs: Rust source filename \"BadFile.rs\" must be lowercase snake_case.rs",
		}},
	}
}

func TestCoreRustHygiene(t *testing.T) {
	t.Parallel()
	for _, rule := range coreRustHygieneRules() {
		t.Run(rule.name, func(t *testing.T) {
			t.Parallel()
			runRustRule(t, "core-rust-good", rule)
		})
	}
}
