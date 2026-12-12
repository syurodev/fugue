package sshconn

import (
	"fmt"
	"go/ast"
	goparser "go/parser"
	"go/token"
	"io/fs"
	"os"
	"path/filepath"
	"runtime/debug"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// insecureHostKeyUses lists the places under root, outside test files, that
// name InsecureIgnoreHostKey: a call, a reference or a dot-imported use.
func insecureHostKeyUses(t *testing.T, root string) []string {
	t.Helper()
	var uses []string
	err := filepath.WalkDir(root, func(path string, d fs.DirEntry, err error) error {
		switch {
		case err != nil:
			return err
		case d.IsDir() && slices.Contains([]string{".git", "node_modules", "desktop", "vendor"}, d.Name()):
			return filepath.SkipDir
		case d.IsDir() || !strings.HasSuffix(path, ".go") || strings.HasSuffix(path, "_test.go"):
			return nil
		}
		file, perr := goparser.ParseFile(token.NewFileSet(), path, nil, 0)
		if perr != nil {
			return fmt.Errorf("parse %s: %w", path, perr)
		}
		if namesInsecureHostKey(file) {
			uses = append(uses, path)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return uses
}

// namesInsecureHostKey reports any use, qualified or dot-imported: all end in
// this identifier.
func namesInsecureHostKey(file *ast.File) bool {
	found := false
	ast.Inspect(file, func(n ast.Node) bool {
		if id, ok := n.(*ast.Ident); ok && id.Name == "InsecureIgnoreHostKey" {
			found = true
		}
		return !found
	})
	return found
}

// SSH-E07: no non-test code uses ssh.InsecureIgnoreHostKey, and the scan finds
// a use when one is added.
func TestSSHE07NoInsecureIgnoreHostKeyInProductionCode(t *testing.T) {
	t.Parallel()
	root, err := filepath.Abs(filepath.Join("..", ".."))
	if err != nil {
		t.Fatal(err)
	}
	if _, statErr := os.Stat(filepath.Join(root, "go.mod")); statErr != nil {
		t.Fatalf("the repository root is not %s: %v", root, statErr)
	}
	if uses := insecureHostKeyUses(t, root); len(uses) != 0 {
		t.Fatalf("InsecureIgnoreHostKey is used in production code: %v", uses)
	}
}

func TestSSHE07ScanFindsAnInsecureUse(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	write := func(name, src string) {
		writeFileT(t, filepath.Join(dir, name), []byte(src))
	}
	write("bad.go", "package x\nimport \"golang.org/x/crypto/ssh\"\nvar _ = ssh.InsecureIgnoreHostKey()\n")
	write("dot.go", "package x\nimport . \"golang.org/x/crypto/ssh\"\nvar _ = InsecureIgnoreHostKey()\n")
	write("fine_test.go", "package x\nimport \"golang.org/x/crypto/ssh\"\nvar _ = ssh.InsecureIgnoreHostKey()\n")
	write("fine.go", "package x\nvar _ = 1\n")
	uses := insecureHostKeyUses(t, dir)
	if len(uses) != 2 {
		t.Fatalf("uses = %v, want bad.go and dot.go only", uses)
	}
}

// SSH-E08: the linked golang.org/x/crypto is at least 0.17 (strict KEX, the
// Terrapin fix), and a client really offers strict KEX to a server.
func TestSSHE08CryptoVersionAndStrictKEX(t *testing.T) {
	t.Parallel()
	info, ok := debug.ReadBuildInfo()
	if !ok {
		t.Fatal("no build info")
	}
	version := ""
	for _, dep := range info.Deps {
		if dep.Path == "golang.org/x/crypto" {
			version = dep.Version
		}
	}
	if major, minor := releaseOf(t, version); major == 0 && minor < 17 {
		t.Fatalf("golang.org/x/crypto %s predates the Terrapin fix (0.17)", version)
	}
	e := newEnv(t)
	if res := e.testResult(); !res.OK {
		t.Fatalf("Test: %+v", res.Failed)
	}
	if !e.srv.offeredStrictKEX() {
		t.Fatal("the client did not offer strict KEX")
	}
}

// releaseOf returns the major and minor numbers of a vMAJOR.MINOR.PATCH version.
func releaseOf(t *testing.T, version string) (major, minor int) {
	t.Helper()
	parts := strings.Split(strings.TrimPrefix(version, "v"), ".")
	if len(parts) < 2 {
		t.Fatalf("x/crypto version %q is not a release", version)
	}
	var err error
	if major, err = strconv.Atoi(parts[0]); err != nil {
		t.Fatal(err)
	}
	if minor, err = strconv.Atoi(parts[1]); err != nil {
		t.Fatal(err)
	}
	return major, minor
}
