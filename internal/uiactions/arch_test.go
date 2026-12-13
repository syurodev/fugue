package uiactions

import (
	"go/ast"
	"go/parser"
	"go/token"
	"io/fs"
	"os"
	"slices"
	"strings"
	"testing"
)

// packageSources lists the non-test Go files of the package.
func packageSources(t *testing.T) []string {
	t.Helper()
	files, err := fs.Glob(os.DirFS("."), "*.go")
	if err != nil {
		t.Fatal(err)
	}
	return slices.DeleteFunc(files, func(name string) bool { return strings.HasSuffix(name, "_test.go") })
}

// importsOf returns the import paths of one source file of the package.
func importsOf(t *testing.T, name string) []string {
	t.Helper()
	src, err := fs.ReadFile(os.DirFS("."), name)
	if err != nil {
		t.Fatal(err)
	}
	parsed, err := parser.ParseFile(token.NewFileSet(), name, src, parser.ImportsOnly)
	if err != nil {
		t.Fatal(err)
	}
	paths := make([]string, 0, len(parsed.Imports))
	for _, imp := range parsed.Imports {
		paths = append(paths, strings.Trim(imp.Path.Value, `"`))
	}
	return paths
}

func TestUIAE06NoPathFromTheRegistryToASave(t *testing.T) {
	t.Parallel()
	allowed := []string{
		"github.com/syurodev/fugue/internal/platform/clock",
		"github.com/syurodev/fugue/internal/platform/errcode",
		"github.com/syurodev/fugue/internal/platform/ids",
	}
	for _, name := range packageSources(t) {
		for _, path := range importsOf(t, name) {
			if strings.Contains(path, "github.com/syurodev/") && !slices.Contains(allowed, path) {
				t.Errorf("%s imports %s: uiactions may not reach a module service", name, path)
			}
			if slices.Contains([]string{"log/slog", "log", "net/http", "database/sql"}, path) {
				t.Errorf("%s imports %s: the package logs nothing and holds no store", name, path)
			}
		}
	}
}

// TestUIAE14TimeComesFromTheClockAndNothingStartsAGoroutine pins two arch
// claims of the package: every time read goes through the injected clock, and
// the package starts no goroutine, so nothing outlives a Close it does not have.
func TestUIAE14TimeComesFromTheClockAndNothingStartsAGoroutine(t *testing.T) {
	t.Parallel()
	forbidden := []string{"Now", "Since", "Until", "After", "AfterFunc", "Sleep", "NewTimer", "NewTicker", "Tick"}
	for _, name := range packageSources(t) {
		parsed, err := parser.ParseFile(token.NewFileSet(), name, nil, 0)
		if err != nil {
			t.Fatal(err)
		}
		ast.Inspect(parsed, func(n ast.Node) bool {
			switch x := n.(type) {
			case *ast.GoStmt:
				t.Errorf("%s starts a goroutine", name)
			case *ast.SelectorExpr:
				if id, ok := x.X.(*ast.Ident); ok && id.Name == "time" && slices.Contains(forbidden, x.Sel.Name) {
					t.Errorf("%s reads time.%s outside the injected clock", name, x.Sel.Name)
				}
			}
			return true
		})
	}
}
