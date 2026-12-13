package arch

import (
	"encoding/json"
	"fmt"
	"regexp"
	"strings"
	"testing"
)

// desktopGoFiles lists the Go files and Go modules under desktop/ (ADR 0003).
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

var allowlistDate = regexp.MustCompile(`^\d{4}-\d{2}-\d{2}$`)

// desktopAuditViolations checks that the desktop dependency audit stays wired
// (SSH-E17, FUG-304): desktop.yml runs scripts/audit.ts under a pinned Bun in
// its own job, `task audit-desktop` runs the same script, and every allowlist
// entry names an advisory, a package, a reason and an expiry date. The script's
// own tests (desktop/scripts/auditCheck.test.ts) cover expiry and stale entries.
func desktopAuditViolations(r repo) ([]string, error) {
	workflow, err := r.read(".github/workflows/desktop.yml")
	if err != nil {
		return nil, err
	}
	taskfile, err := r.read("Taskfile.yml")
	if err != nil {
		return nil, err
	}
	raw, err := r.read("desktop/audit-allowlist.json")
	if err != nil {
		return nil, err
	}
	entries, err := allowlistViolations(raw)
	if err != nil {
		return nil, err
	}
	out := auditJobViolations(workflow)
	if !strings.Contains(taskfile, "\n  audit-desktop:\n") || !strings.Contains(taskfile, "bun scripts/audit.ts") {
		out = append(out, "Taskfile.yml has no audit-desktop target running scripts/audit.ts")
	}
	return append(out, entries...), nil
}

func auditJobViolations(workflow string) []string {
	var out []string
	// The weekly run is what makes allowlist expiry and new advisories bite.
	for _, want := range []string{"schedule:", "- cron:", "workflow_dispatch:"} {
		if !strings.Contains(workflow, want) {
			out = append(out, fmt.Sprintf("desktop.yml has no weekly audit trigger: lacks %q", want))
		}
	}
	_, job, ok := strings.Cut(workflow, "\n  audit:\n")
	if !ok {
		return append(out, "desktop.yml has no audit job")
	}
	if i := strings.Index(job, "\n  # "); i >= 0 {
		job = job[:i]
	}
	for _, want := range []string{"needs.changes.outputs.desktop == 'true'", "github.event_name != 'pull_request'", "bun-version: 1.4.5", "run: bun scripts/audit.ts", "working-directory: desktop"} {
		if !strings.Contains(job, want) {
			out = append(out, fmt.Sprintf("the desktop.yml audit job lacks %q", want))
		}
	}
	return out
}

func allowlistViolations(raw string) ([]string, error) {
	var list struct {
		Entries []struct {
			ID      string `json:"id"`
			Package string `json:"package"`
			Reason  string `json:"reason"`
			Expires string `json:"expires"`
		} `json:"entries"`
	}
	if err := json.Unmarshal([]byte(raw), &list); err != nil {
		return nil, fmt.Errorf("desktop/audit-allowlist.json is not valid JSON: %w", err)
	}
	var out []string
	for _, e := range list.Entries {
		if e.ID == "" || e.Package == "" || strings.TrimSpace(e.Reason) == "" || !allowlistDate.MatchString(e.Expires) {
			out = append(out, fmt.Sprintf("allowlist entry %q needs an id, a package, a reason and an expiry date", e.ID))
		}
	}
	return out, nil
}

func TestSSHE17DesktopDependencyAudit(t *testing.T) {
	t.Parallel()
	got, err := desktopAuditViolations(repo{root: repoRoot})
	if err != nil {
		t.Fatal(err)
	}
	expectNone(t, got)
}
