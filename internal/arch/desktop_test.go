package arch

import (
	"strings"
	"testing"
)

// desktopGoFiles lists the Go files and Go modules under desktop/ (ADR 0003; the
// Electron client is frozen since FUG-407, and this rule stays so it never joins the core module).
// The Electron client is TypeScript and talks to the host only through the
// Host API, so nothing under desktop/ may be Go: a Go file there would join
// the core module (or a module of its own) and could import core packages.
func desktopGoFiles(r repo) ([]string, error) {
	files, err := r.files()
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		if !strings.HasPrefix(f, "desktop/") {
			continue
		}
		if strings.HasSuffix(f, ".go") || strings.HasSuffix(f, "/go.mod") || strings.HasSuffix(f, "/go.work") {
			out = append(out, f+": desktop/ holds no Go code; the core module never imports it and it reaches the core only through the Host API")
		}
	}
	return out, nil
}

func TestCoreNeverImportsDesktop(t *testing.T) {
	t.Parallel()
	t.Run("repository", func(t *testing.T) {
		t.Parallel()
		got, err := desktopGoFiles(repo{root: repoRoot})
		if err != nil {
			t.Fatal(err)
		}
		expectNone(t, got)
	})
	t.Run("clean fixture", func(t *testing.T) {
		t.Parallel()
		got, err := desktopGoFiles(fixture("desktop-good"))
		if err != nil {
			t.Fatal(err)
		}
		expectNone(t, got)
	})
	t.Run("violations", func(t *testing.T) {
		t.Parallel()
		got, err := desktopGoFiles(fixture("desktop-bad"))
		if err != nil {
			t.Fatal(err)
		}
		expectViolations(t, got,
			"desktop/go.mod: desktop/ holds no Go code; the core module never imports it and it reaches the core only through the Host API",
			"desktop/tool/main.go: desktop/ holds no Go code; the core module never imports it and it reaches the core only through the Host API",
		)
	})
}
