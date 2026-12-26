package main

import (
	"context"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"io"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
)

// changeScope is what a pull request's changed files require of the CI test
// jobs (quality-gates §9): code changes run the Go jobs and the Linux tests;
// the PR fuzzes only the changed packages that declare a fuzz target; platform
// changes mark the macOS tests that main and the nightly run; a changed test
// file adds its package to the stress rerun.
type changeScope struct {
	code     bool
	platform bool
	// rust is set when an input of the desktop-gpui/ build or its tests
	// changed, for the gpui job (FUG-583).
	rust bool
	// core is set when an input of the core/ Rust workspace or its tests
	// changed, for the core job (FUG-567).
	core bool
	// testPkgs are the core packages whose test files changed, as go package
	// patterns, for the PR stress job (quality-gates §6).
	testPkgs []string
	// testRuns are the Test and Fuzz functions declared in those changed test
	// files, for the stress job's -run: rerunning a whole heavy package ten
	// times cannot fit the 10-minute package timeout.
	testRuns []string
	// fuzzPkgs are the changed Go packages that declare a fuzz target, for
	// the PR fuzz-short job: a PR fuzzes only what it touched, and the
	// nightly fuzzes everything (quality-gates §9).
	fuzzPkgs []string
}

const (
	allPackages = "./..."
	goExt       = ".go"
	// taskfile and prCI are gate definitions several path lists name.
	taskfile = "Taskfile.yml"
	prCI     = ".github/workflows/pr.yml"
)

// everything is the fail-safe scope: when the change set cannot be read, every
// job runs.
func everything() changeScope {
	return changeScope{code: true, platform: true, rust: true, core: true, fuzzPkgs: []string{allPackages}}
}

// platformTrees are the trees whose code is platform-specific even where a
// file carries no build constraint: process trees, sockets and peer
// credentials, the data-directory lock, sandbox backends, shadow git and the
// entry points.
func platformTrees() []string {
	return []string{
		"cmd/", "internal/process/", "internal/hostapi/", "internal/storage/",
		"internal/sandbox/", "internal/snapshot/",
	}
}

// platformFiles are the files that change how every platform builds or runs,
// including the workflows that define a macOS job running the core Go suite:
// pr.yml and build.yml (test and stress), main.yml (tests on every merge),
// nightly.yml (repeat-tests), cache.yml (the macOS Go cache those jobs use)
// and release.yml (release-check). The other workflow (pr-meta.yml) runs no
// macOS core job, so editing it needs no macOS run.
func platformFiles() []string {
	return []string{
		"go.mod", "go.sum", taskfile,
		prCI, ".github/workflows/build.yml",
		".github/workflows/main.yml", ".github/workflows/nightly.yml",
		".github/workflows/cache.yml", ".github/workflows/release.yml",
	}
}

// goosSuffixes are the file-name suffixes Go uses for platform-specific files,
// plus the `_other` and `_unix` names this repository uses for the remainder.
func goosSuffixes() []string {
	return []string{
		"_darwin", "_linux", "_windows", "_freebsd", "_openbsd", "_netbsd",
		"_dragonfly", "_solaris", "_illumos", "_aix", "_unix", "_other", "_bsd",
	}
}

// noGoTrees are the trees no Go job reads: the GPUI desktop client is a Rust
// crate with its own toolchain (ADR 0004), and the frozen Electron client
// (ADR 0003, FUG-407) is TypeScript no CI job builds any more. The core reaches
// both only through the Host API. The Rust core (core/) is read by no Go job
// either: the Go tests that build and drive its binaries also run in the core
// job of pr.yml. A Go file in any of these trees is still a Go input
// (isGoInput), so the arch rule that keeps Go out of desktop/ keeps running.
func noGoTrees() []string {
	return []string{"desktop-gpui/", "desktop/", "core/"}
}

// goReadDocs are the Markdown files a Go test reads, found by grepping the
// tests for the paths they open: the layer and table rows of the ADRs
// (internal/arch layers_test.go and tables_test.go), the dependency table
// (deps_test.go), the error-code tables (errcodes_test.go), the verification
// registry (internal/arch verification_test.go and the release evidence of
// cmd/fuguegate) and this repository's gate document (cmd/fuguegate
// review_test.go). A change to one runs the Go jobs.
func goReadDocs() []string {
	return []string{
		"docs/adr/0001-package-layout.md", "docs/adr/0002-vendor-domain.md",
		"docs/dependencies.md", "docs/error-codes.md",
		"docs/quality-gates.md", "docs/verification.md",
	}
}

// isGoInput reports whether a file is an input of the Go build or its tests
// whatever tree it sits in: module files, Go sources, embedded SQL, probe patches
// and proto sources. A tree that no Go job reads (desktop-gpui/, docs/adr/) still
// runs the Go jobs when it carries one.
func isGoInput(file string) bool {
	switch path.Base(file) {
	case "go.mod", "go.sum", "go.work", "go.work.sum":
		return true
	}
	return slices.Contains([]string{goExt, ".sql", ".patch", ".proto"}, path.Ext(file))
}

// isNoGoPath reports whether a changed file is one no Go job reads: the GPUI
// tree, Markdown, and the ADR directory, except the documents above. Markdown
// under testdata is a fixture and counts as code. The arch job, which reads
// the roadmap and the ADRs, runs on every pull request regardless.
func isNoGoPath(file string) bool {
	if isGoInput(file) {
		return false
	}
	if slices.Contains(goReadDocs(), file) {
		return false
	}
	if strings.HasPrefix(file, "testdata/") || strings.Contains(file, "/testdata/") {
		return false
	}
	for _, tree := range noGoTrees() {
		if strings.HasPrefix(file, tree) {
			return true
		}
	}
	return strings.HasSuffix(file, ".md") || strings.HasPrefix(file, "docs/adr/")
}

// rustPathFilter lists, in the path-filter syntax of GitHub Actions, what the
// desktop-gpui/ build, its tests and the gpui job read: the workspace (without
// its Markdown and screenshots), the protos its build script compiles, the
// fonts it embeds, the fixture a Rust test embeds, a cargo configuration cargo
// would pick up and the job's own definition. A later pattern overrides an
// earlier one. gpui.yml repeats the list as its push filter.
func rustPathFilter() []string {
	return []string{
		"desktop-gpui/**", "!desktop-gpui/**/*.md", "!desktop-gpui/shots/**",
		"proto/**/*.proto",
		"desktop/src/kit/fonts/**",
		"internal/transcript/testdata/format_duration.json",
		".cargo/**",
		taskfile, prCI, ".github/workflows/gpui.yml",
	}
}

// pathPattern compiles one path-filter pattern: ** spans directories, * does not.
func pathPattern(glob string) *regexp.Regexp {
	expr := regexp.QuoteMeta(glob)
	expr = strings.ReplaceAll(expr, `\*\*/`, `(?:.*/)?`)
	expr = strings.ReplaceAll(expr, `\*\*`, `.*`)
	expr = strings.ReplaceAll(expr, `\*`, `[^/]*`)
	return regexp.MustCompile("^" + expr + "$")
}

// corePathFilter lists, in the path-filter syntax of GitHub Actions, what the
// core/ Rust workspace build, its tests and the core job read (FUG-567).
func corePathFilter() []string {
	return []string{
		"core/**", "!core/**/*.md",
		"proto/**/*.proto",
		".cargo/**",
		// Ported to core/, whose tests also read their migrations and testdata,
		// and the Go host and tests the core job compares it with (FUG-615), and a list of the GPUI client a core test reads.
		"cmd/fugue/*.go", "internal/**/*.go", "internal/**/*.sql", "internal/vault/testdata/**", "internal/crypto/testdata/**", "internal/transcript/testdata/**", "internal/vendor/testdata/**", "internal/vendoradapter/claude/testdata/**", "pkg/**/*.go", "go.*", "desktop-gpui/crates/fugue-hostlink/testdata/**",
		taskfile, prCI,
	}
}

// isCoreInput reports whether a change to file can change the result of the
// core job: the last pattern of corePathFilter that matches it decides.
func isCoreInput(file string) bool {
	return matchesPathFilter(file, corePathFilter())
}

// matchesPathFilter evaluates a GitHub Actions-style path filter list where a
// later pattern overrides an earlier one.
func matchesPathFilter(file string, patterns []string) bool {
	input := false
	for _, pattern := range patterns {
		glob, excluded := strings.CutPrefix(pattern, "!")
		if pathPattern(glob).MatchString(file) {
			input = !excluded
		}
	}
	return input
}

// isRustInput reports whether a change to file can change the result of the
// gpui job: the last pattern of rustPathFilter that matches it decides.
func isRustInput(file string) bool {
	return matchesPathFilter(file, rustPathFilter())
}

// isPlatformPath reports whether a changed path is platform-specific by its
// location or name alone.
func isPlatformPath(file string) bool {
	for _, tree := range platformTrees() {
		if strings.HasPrefix(file, tree) {
			return true
		}
	}
	for _, f := range platformFiles() {
		if file == f {
			return true
		}
	}
	if path.Ext(file) != goExt {
		return false
	}
	base := strings.TrimSuffix(strings.TrimSuffix(path.Base(file), ".go"), "_test")
	for _, suffix := range goosSuffixes() {
		if strings.HasSuffix(base, suffix) || strings.Contains(base, suffix+"_") {
			return true
		}
	}
	return false
}

// hasBuildConstraint reports whether a Go file in dir carries a //go:build
// line before its package clause. A file that cannot be read (deleted in the
// change, or unreadable) counts as constrained: the fail-safe answer runs the
// macOS tests.
func hasBuildConstraint(dir, file string) bool {
	root, err := os.OpenRoot(dir)
	if err != nil {
		return true
	}
	data, readErr := root.ReadFile(filepath.FromSlash(file))
	if closeErr := root.Close(); readErr != nil || closeErr != nil {
		return true
	}
	for line := range strings.Lines(string(data)) {
		line = strings.TrimSpace(line)
		if strings.HasPrefix(line, "//go:build ") {
			return true
		}
		if strings.HasPrefix(line, "package ") {
			return false
		}
	}
	return false
}

// classifyChanges decides which test jobs a change set needs. An empty set is
// treated as unknown and runs everything.
func classifyChanges(dir string, changed []string) changeScope {
	var scope changeScope
	seen := false
	for _, raw := range changed {
		file := strings.TrimSpace(raw)
		if file == "" {
			continue
		}
		seen = true
		scope.add(dir, file)
	}
	if !seen {
		return everything()
	}
	slices.Sort(scope.testPkgs)
	slices.Sort(scope.testRuns)
	slices.Sort(scope.fuzzPkgs)
	return scope
}

// add folds one changed file into the scope.
func (s *changeScope) add(dir, file string) {
	s.rust = s.rust || isRustInput(file)
	s.core = s.core || isCoreInput(file)
	if isNoGoPath(file) {
		return
	}
	s.code = true
	s.addTestFile(dir, file)
	s.fuzzPkgs = addFuzzPackage(dir, s.fuzzPkgs, file)
	if isPlatformPath(file) || (path.Ext(file) == goExt && hasBuildConstraint(dir, file)) {
		s.platform = true
	}
}

// fuzzDecl matches a fuzz function the way go test selects one: Fuzz alone
// or followed by a non-lowercase rune.
var fuzzDecl = regexp.MustCompile(`(?m)^func Fuzz(?:[^a-z]|$)`)

// fuzzPackageDir is the package directory a changed file belongs to for the
// fuzz job: the directory of a Go file, or the package that owns a fuzz corpus
// entry. Other files, and Go files inside a testdata tree, belong to none.
func fuzzPackageDir(file string) (string, bool) {
	if before, _, corpus := strings.Cut(file, "/testdata/fuzz/"); corpus {
		return before, true
	}
	if path.Ext(file) == goExt && !strings.Contains(file, "testdata/") {
		return path.Dir(file), true
	}
	return "", false
}

// addFuzzPackage appends the package pattern of a changed Go file or fuzz
// corpus entry when that package declares a fuzz target in a test file. A
// package that no longer exists (deleted in the change) has nothing to fuzz.
func addFuzzPackage(dir string, pkgs []string, file string) []string {
	pkgDir, ok := fuzzPackageDir(file)
	if !ok {
		return pkgs
	}
	pattern := "./" + pkgDir
	if pkgDir == "." {
		pattern = "."
	}
	if slices.Contains(pkgs, pattern) || !declaresFuzz(dir, pkgDir) {
		return pkgs
	}
	return append(pkgs, pattern)
}

// declaresFuzz reports whether a test file of the package directory declares a
// fuzz target. Unreadable directories and files declare none.
func declaresFuzz(dir, pkgDir string) bool {
	root, err := os.OpenRoot(dir)
	if err != nil {
		return false
	}
	found := fuzzInDir(root, pkgDir)
	return root.Close() == nil && found
}

func fuzzInDir(root *os.Root, pkgDir string) bool {
	entries, err := fs.ReadDir(root.FS(), pkgDir)
	if err != nil {
		return false
	}
	for _, e := range entries {
		if e.IsDir() || !strings.HasSuffix(e.Name(), "_test.go") {
			continue
		}
		data, readErr := root.ReadFile(path.Join(pkgDir, e.Name()))
		if readErr == nil && fuzzDecl.Match(data) {
			return true
		}
	}
	return false
}

// isCoreTestFile reports whether a changed file is a core test file the
// stress job can rerun.
func isCoreTestFile(file string) bool {
	return strings.HasSuffix(file, "_test.go") &&
		file != "testdata" && !strings.Contains(file, "testdata/")
}

// addTestFile records a changed core test file for the stress rerun.
func (s *changeScope) addTestFile(dir, file string) {
	s.testPkgs = addTestPackage(dir, s.testPkgs, file)
	if isCoreTestFile(file) {
		s.testRuns = addTestNames(dir, s.testRuns, file)
	}
}

// addTestPackage appends the package pattern of a changed core test file. testdata trees are fixtures and a deleted
// file leaves nothing to rerun.
func addTestPackage(dir string, pkgs []string, file string) []string {
	if !isCoreTestFile(file) {
		return pkgs
	}
	pkg := "./" + path.Dir(file)
	if _, err := os.Stat(filepath.Join(dir, filepath.FromSlash(path.Dir(file)))); err != nil || slices.Contains(pkgs, pkg) {
		return pkgs
	}
	return append(pkgs, pkg)
}

// addTestNames appends the Test and Fuzz functions a changed test file
// declares. A file that cannot be read or parsed (deleted, or broken) adds
// nothing: the stress job then has nothing to rerun, and the regular test job
// still runs the package once.
func addTestNames(dir string, names []string, file string) []string {
	root, err := os.OpenRoot(dir)
	if err != nil {
		return names
	}
	data, readErr := root.ReadFile(filepath.FromSlash(file))
	if closeErr := root.Close(); readErr != nil || closeErr != nil {
		return names
	}
	parsed, err := parser.ParseFile(token.NewFileSet(), file, data, parser.SkipObjectResolution)
	if err != nil {
		return names
	}
	for _, decl := range parsed.Decls {
		fn, ok := decl.(*ast.FuncDecl)
		if !ok || fn.Recv != nil || !isTestName(fn.Name.Name) || slices.Contains(names, fn.Name.Name) {
			continue
		}
		names = append(names, fn.Name.Name)
	}
	return names
}

// isTestName reports whether a function name is one go test runs by itself:
// Test or Fuzz followed by a non-lowercase rune. TestMain is the package
// entry point, not a test.
func isTestName(name string) bool {
	for _, prefix := range []string{"Test", "Fuzz"} {
		rest, ok := strings.CutPrefix(name, prefix)
		if !ok || name == "TestMain" {
			continue
		}
		return rest == "" || rest[0] < 'a' || rest[0] > 'z'
	}
	return false
}

// runPattern is the anchored -run regexp for the given test names.
func runPattern(names []string) string {
	if len(names) == 0 {
		return ""
	}
	return "^(" + strings.Join(names, "|") + ")$"
}

// changedPaths lists the files of a revision range as they are named in the
// tree. -z keeps git from quoting a name (a quoted path matches no pattern) and
// --no-renames lists both sides of a rename, so a file moved away still counts.
func changedPaths(ctx context.Context, dir, revisions string) ([]string, error) {
	stdout, stderr, err := runCommand(ctx, dir, "git", "diff", "--name-only", "--no-renames", "-z", revisions)
	if err != nil {
		return nil, fmt.Errorf("%w: git diff %s: %w\n%s", ErrCommand, revisions, err, stderr)
	}
	return strings.Split(strings.TrimSuffix(stdout, "\x00"), "\x00"), nil
}

// runChanges prints the change scope as GitHub Actions step outputs. It never
// fails on a diff it cannot compute: it prints the fail-safe scope instead,
// so a broken diff can only make CI run more, never less.
func runChanges(ctx context.Context, args []string, stdout io.Writer) error {
	fs := newFlags("changes")
	base := fs.String("base", "", "base commit; changed files are base...head")
	head := fs.String("head", "HEAD", "head commit")
	files := fs.String("files", "", "comma-separated changed files, instead of -base and -head")
	dir := fs.String("dir", ".", "repository directory")
	if err := fs.Parse(args); err != nil {
		return fmt.Errorf("%w: %w", ErrUsage, err)
	}
	scope := everything()
	switch {
	case *files != "":
		scope = classifyChanges(*dir, strings.Split(*files, ","))
	case *base != "":
		if changed, err := changedPaths(ctx, *dir, *base+"..."+*head); err == nil {
			scope = classifyChanges(*dir, changed)
		}
	default:
		return fmt.Errorf("%w: changes needs -files or -base", ErrUsage)
	}
	if err := say(stdout, "code=%t", scope.code); err != nil {
		return err
	}
	if err := say(stdout, "platform=%t", scope.platform); err != nil {
		return err
	}
	if err := say(stdout, "rust=%t", scope.rust); err != nil {
		return err
	}
	if err := say(stdout, "core=%t", scope.core); err != nil {
		return err
	}
	if err := say(stdout, "test_pkgs=%s", strings.Join(scope.testPkgs, " ")); err != nil {
		return err
	}
	if err := say(stdout, "test_run=%s", runPattern(scope.testRuns)); err != nil {
		return err
	}
	return say(stdout, "fuzz_pkgs=%s", strings.Join(scope.fuzzPkgs, " "))
}
