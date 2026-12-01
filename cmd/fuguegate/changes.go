package main

import (
	"context"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"io"
	"os"
	"path"
	"path/filepath"
	"slices"
	"strings"
)

// changeScope is what a pull request's changed files require of the CI test
// jobs (quality-gates §9): code changes run the Linux tests, coverage and
// short fuzzing; platform changes also run the macOS tests; a ui change also
// runs the ui/ module's own workflow; a changed test file adds its package to
// the stress rerun. The client, generated code and proto
// sources count as ui changes because the app builds against all three. A
// desktop change runs the desktop/ workflow (the Electron client, ADR 0003):
// it is triggered by desktop/ itself and by proto/, whose generated
// TypeScript lives in desktop/src/gen.
type changeScope struct {
	code     bool
	platform bool
	ui       bool
	desktop  bool
	// testPkgs are the core packages whose test files changed, as go package
	// patterns, for the PR stress job (quality-gates §6).
	testPkgs []string
	// testRuns are the Test and Fuzz functions declared in those changed test
	// files, for the stress job's -run: rerunning a whole heavy package ten
	// times cannot fit the 10-minute package timeout.
	testRuns []string
}

// everything is the fail-safe scope: when the change set cannot be read, every
// job runs.
func everything() changeScope {
	return changeScope{code: true, platform: true, ui: true, desktop: true}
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
// and release.yml (release-check). The other workflows (ui.yml, pr-meta.yml,
// desktop.yml) run no macOS core job, so editing them needs no macOS run.
func platformFiles() []string {
	return []string{
		"go.mod", "go.sum", "Taskfile.yml",
		".github/workflows/pr.yml", ".github/workflows/build.yml",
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

// isDocsOnly reports whether a changed file is documentation no test reads.
// Markdown under testdata is a fixture, and docs/quality-gates.md is read by
// the fuguegate tests, so both count as code. The arch job, which reads the
// roadmap and the ADRs, runs on every pull request regardless.
func isDocsOnly(file string) bool {
	if !strings.HasSuffix(file, ".md") || file == "docs/quality-gates.md" {
		return false
	}
	return !strings.HasPrefix(file, "testdata/") && !strings.Contains(file, "/testdata/")
}

// uiTrees are the trees the ui/ module builds on: its own code, the public
// client and generated code it imports, and the proto sources the generated
// code comes from.
func uiTrees() []string {
	return []string{"ui/", "pkg/", "proto/"}
}

// desktopTrees are the trees the desktop/ project builds on: its own code
// (generated TypeScript included) and the proto sources that code comes from.
// It reaches the core only through the Host API, so pkg/ is not among them.
func desktopTrees() []string {
	return []string{"desktop/", "proto/"}
}

// isDesktopPath reports whether a changed path needs the desktop/ workflow.
func isDesktopPath(file string) bool {
	for _, tree := range desktopTrees() {
		if strings.HasPrefix(file, tree) {
			return true
		}
	}
	return false
}

// isUIPath reports whether a changed path needs the ui/ module's workflow.
func isUIPath(file string) bool {
	for _, tree := range uiTrees() {
		if strings.HasPrefix(file, tree) {
			return true
		}
	}
	return false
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
	if path.Ext(file) != ".go" {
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
	return scope
}

// add folds one changed file into the scope.
func (s *changeScope) add(dir, file string) {
	s.ui = s.ui || isUIPath(file)
	s.desktop = s.desktop || isDesktopPath(file)
	if isDocsOnly(file) {
		return
	}
	s.code = true
	s.addTestFile(dir, file)
	if strings.HasPrefix(file, "ui/") || strings.HasPrefix(file, "desktop/") {
		// A ui or desktop change never makes the core platform-specific:
		// each has its own workflow. desktop/ still counts as code so the
		// arch test that keeps Go out of it (ADR 0003) runs.
		return
	}
	if isPlatformPath(file) || (path.Ext(file) == ".go" && hasBuildConstraint(dir, file)) {
		s.platform = true
	}
}

// isCoreTestFile reports whether a changed file is a core test file the
// stress job can rerun.
func isCoreTestFile(file string) bool {
	return strings.HasSuffix(file, "_test.go") && !strings.HasPrefix(file, "ui/") &&
		file != "testdata" && !strings.Contains(file, "testdata/")
}

// addTestFile records a changed core test file for the stress rerun.
func (s *changeScope) addTestFile(dir, file string) {
	s.testPkgs = addTestPackage(dir, s.testPkgs, file)
	if isCoreTestFile(file) {
		s.testRuns = addTestNames(dir, s.testRuns, file)
	}
}

// addTestPackage appends the package pattern of a changed core test file. The
// ui/ module has its own workflow, testdata trees are fixtures and a deleted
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
		if out, err := capture(ctx, *dir, "git", "diff", "--name-only", *base+"..."+*head); err == nil {
			scope = classifyChanges(*dir, strings.Split(strings.TrimSpace(out), "\n"))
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
	if err := say(stdout, "ui=%t", scope.ui); err != nil {
		return err
	}
	if err := say(stdout, "desktop=%t", scope.desktop); err != nil {
		return err
	}
	if err := say(stdout, "test_pkgs=%s", strings.Join(scope.testPkgs, " ")); err != nil {
		return err
	}
	return say(stdout, "test_run=%s", runPattern(scope.testRuns))
}
