package arch

import (
	"fmt"
	"path"
	"regexp"
	"slices"
	"strings"
	"testing"

	"github.com/pelletier/go-toml/v2"
)

// The structure rules of the GPUI client (FUG-389, ADR 0004). They read Cargo.toml
// and .rs files as text or TOML and never run cargo, so they cost no Rust build.
//
// Layout under desktop-gpui/: crates/<id>/Cargo.toml, where <id> is one of the
// rows of gpuiCrateTable. The ids under crates/fugue-modules/ form one family.

const (
	gpuiRoot       = "desktop-gpui"
	gpuiCratesDir  = gpuiRoot + "/crates/"
	gpuiKitDir     = gpuiCratesDir + "fugue-kit/"
	gpuiHostlink   = "fugue-hostlink"
	gpuiModules    = "fugue-modules/*"
	gpuiFileLimit  = 400
	gpuiModulesDir = "fugue-modules/"
)

// gpuiCrateTable is the crate table: each crate, and the fugue crates it may
// depend on. A fugue-modules/<name> crate matches the fugue-modules/* row, and a
// dependency on any module is written fugue-modules/* in the allowed lists.
var gpuiCrateTable = map[string][]string{
	"fugue-kit":   {},
	gpuiHostlink:  {},
	"fugue-store": {gpuiHostlink},
	gpuiModules:   {"fugue-store", "fugue-kit"},
	"fugue-app":   {gpuiModules, "fugue-store", "fugue-kit"},
}

// gpuiForbiddenInHostlink are the GPUI crates the hostlink must not depend on:
// it is the part of the client that runs without a window.
var gpuiForbiddenInHostlink = []string{"gpui", "gpui-component", "gpui-kit-assets", "gpui-platform"}

var (
	gpuiRPCPath = regexp.MustCompile(`/fugue\.[a-z]+\.v1\.`)
	// A colour value is a call that builds one. Hex literals are only colours inside such a call:
	// a bare 0x constant (a seed, a mask, a magic number) is not, so it is not flagged.
	gpuiColourCall = regexp.MustCompile(`\b(rgba?|hsla?)\s*\(|\b(Hsla|Rgba)\s*\{`)
	gpuiHexColour  = regexp.MustCompile(`(?i)\b\w*(rgb|hex|colou?r|hsl)\w*\s*\(\s*0x[0-9a-f]{6}(?:[0-9a-f]{2})?\b`)
	gpuiTodoWord   = regexp.MustCompile(`\bTODO\b`)
	gpuiTodoIssue  = regexp.MustCompile(`\bTODO\b.*\bFUG-\d+\b`)
	gpuiAllowLint  = regexp.MustCompile(`#!?\[allow\(([^\]]*)\)\]`)
	gpuiLintName   = regexp.MustCompile(`unwrap_used|expect_used|todo|unimplemented|dbg_macro|unsafe_code`)
)

// gpuiCrate is one crates/<id>/Cargo.toml.
type gpuiCrate struct {
	id   string // path under crates/, e.g. "fugue-modules/session"
	name string // [package] name
	deps map[string]bool
	lint map[string]any // the crate's [lints] table
}

func (c gpuiCrate) dir() string { return gpuiCratesDir + c.id + "/" }

// tomlDependencies collects the package names of every dependencies table in a
// manifest, whatever its section: [dependencies], [dev-dependencies],
// [build-dependencies], and the same under [target.<cfg>] or [workspace].
func tomlDependencies(m map[string]any, into map[string]bool) {
	for key, v := range m {
		table, ok := v.(map[string]any)
		if !ok {
			continue
		}
		if key == "dependencies" || key == "dev-dependencies" || key == "build-dependencies" {
			for dep, spec := range table {
				into[dependencyPackage(dep, spec)] = true
			}
			continue
		}
		tomlDependencies(table, into)
	}
}

// dependencyPackage is the crate a dependency entry names: its package = "..."
// rename when it has one, else its key. Cargo treats - and _ alike in names.
func dependencyPackage(key string, spec any) string {
	if t, ok := spec.(map[string]any); ok {
		if p, ok := t["package"].(string); ok {
			key = p
		}
	}
	return strings.ReplaceAll(key, "_", "-")
}

func parseToml(r repo, rel string) (map[string]any, error) {
	src, err := r.read(rel)
	if err != nil {
		return nil, err
	}
	var m map[string]any
	if err := toml.Unmarshal([]byte(src), &m); err != nil {
		return nil, fmt.Errorf("parse %s: %w", rel, err)
	}
	return m, nil
}

// gpuiCrates lists the crates under desktop-gpui/crates/, by Cargo.toml.
func gpuiCrates(r repo) ([]gpuiCrate, error) {
	files, err := r.files("Cargo.toml")
	if err != nil {
		return nil, err
	}
	var out []gpuiCrate
	for _, f := range files {
		id, ok := strings.CutPrefix(f, gpuiCratesDir)
		if !ok || path.Base(f) != "Cargo.toml" {
			continue
		}
		m, err := parseToml(r, f)
		if err != nil {
			return nil, err
		}
		c := gpuiCrate{id: path.Dir(id), deps: map[string]bool{}}
		if pkg, ok := m["package"].(map[string]any); ok {
			c.name, _ = pkg["name"].(string)
		}
		tomlDependencies(m, c.deps)
		c.lint, _ = m["lints"].(map[string]any)
		out = append(out, c)
	}
	return out, nil
}

// gpuiRustFiles lists the .rs files of the client, skipping a local build directory.
func gpuiRustFiles(r repo) ([]string, error) {
	files, err := r.files(".rs")
	if err != nil {
		return nil, err
	}
	return slices.DeleteFunc(files, func(f string) bool {
		return !strings.HasPrefix(f, gpuiRoot+"/") || strings.HasPrefix(f, gpuiRoot+"/target/")
	}), nil
}

// gpuiTableRow maps a crate id to its row of the crate table.
func gpuiTableRow(id string) string {
	if strings.HasPrefix(id, gpuiModulesDir) {
		return gpuiModules
	}
	return id
}

// gpuiGraphViolations is rule 1: the fugue-to-fugue dependencies follow the crate
// table, and no crate exists outside it.
func gpuiGraphViolations(r repo) ([]string, error) {
	crates, err := gpuiCrates(r)
	if err != nil {
		return nil, err
	}
	byName := map[string]gpuiCrate{}
	for _, c := range crates {
		byName[c.name] = c
	}
	var out []string
	for _, c := range crates {
		allowed, ok := gpuiCrateTable[gpuiTableRow(c.id)]
		if !ok {
			out = append(out, fmt.Sprintf("%sCargo.toml: crate %q is not in the crate table (kit, hostlink, store, modules/*, app)", c.dir(), c.id))
			continue
		}
		for dep := range c.deps {
			target, known := byName[dep]
			switch {
			case !known && strings.HasPrefix(dep, "fugue-"):
				out = append(out, fmt.Sprintf("%sCargo.toml: %s depends on %q, which is no crate of the workspace", c.dir(), c.id, dep))
			case !known:
				continue
			case !slices.Contains(allowed, gpuiTableRow(target.id)):
				out = append(out, fmt.Sprintf("%sCargo.toml: %s may not depend on %s (allowed: %s)", c.dir(), c.id, target.id, strings.Join(allowed, ", ")))
			}
		}
	}
	slices.Sort(out)
	return out, nil
}

// gpuiNoGPUIViolations is rule 2: the hostlink has no GPUI crate in any dependency section.
func gpuiNoGPUIViolations(r repo) ([]string, error) {
	crates, err := gpuiCrates(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, c := range crates {
		if c.id != gpuiHostlink {
			continue
		}
		for _, banned := range gpuiForbiddenInHostlink {
			if c.deps[banned] {
				out = append(out, fmt.Sprintf("%sCargo.toml: %s depends on %s; the hostlink has no GPUI", c.dir(), c.id, banned))
			}
		}
	}
	slices.Sort(out)
	return out, nil
}

// gpuiRPCViolations is rule 3: RPC paths such as /fugue.host.v1.HostService appear only in the hostlink.
func gpuiRPCViolations(r repo) ([]string, error) {
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		if strings.HasPrefix(f, gpuiCratesDir+gpuiHostlink+"/") {
			continue
		}
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		for i, line := range strings.Split(src, "\n") {
			if gpuiRPCPath.MatchString(line) {
				out = append(out, fmt.Sprintf("%s:%d: an RPC path outside crates/%s/", f, i+1, gpuiHostlink))
			}
		}
	}
	return out, nil
}

// gpuiSizeViolations is rule 4: every .rs file has gpuiFileLimit lines or fewer.
func gpuiSizeViolations(r repo) ([]string, error) {
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		if n := strings.Count(src, "\n"); n > gpuiFileLimit {
			out = append(out, fmt.Sprintf("%s has %d lines, limit %d", f, n, gpuiFileLimit))
		}
	}
	return out, nil
}

// gpuiDocViolations is rule 5: the lib.rs or main.rs of each crate starts with a //! block that has a
// Purpose:, an Owner: and a Callers: line, each with a value.
func gpuiDocViolations(r repo) ([]string, error) {
	crates, err := gpuiCrates(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, c := range crates {
		found := false
		for _, entry := range []string{"lib.rs", "main.rs"} {
			src, err := r.read(c.dir() + "src/" + entry)
			if err != nil {
				continue // not every crate has both
			}
			found = true
			out = append(out, gpuiCrateDocProblems(c.dir()+"src/"+entry, src)...)
		}
		if !found {
			out = append(out, fmt.Sprintf("%ssrc: no lib.rs or main.rs to hold the crate doc", c.dir()))
		}
	}
	return out, nil
}

func gpuiCrateDocProblems(file, src string) []string {
	var doc []string
	for _, line := range strings.Split(src, "\n") {
		text, ok := strings.CutPrefix(line, "//!")
		if !ok {
			break
		}
		doc = append(doc, strings.TrimSpace(text))
	}
	if len(doc) == 0 {
		return []string{file + ": does not start with a //! crate doc"}
	}
	var out []string
	for _, key := range []string{"Purpose:", "Owner:", "Callers:"} {
		ok := slices.ContainsFunc(doc, func(l string) bool {
			value, has := strings.CutPrefix(l, key)
			return has && strings.TrimSpace(value) != ""
		})
		if !ok {
			out = append(out, fmt.Sprintf("%s: the crate doc has no %q line with a value", file, key))
		}
	}
	return out
}

// gpuiColourViolations is rule 6: colour values live in fugue-kit only.
func gpuiColourViolations(r repo) ([]string, error) {
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		if strings.HasPrefix(f, gpuiKitDir) {
			continue
		}
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		for i, line := range strings.Split(src, "\n") {
			if strings.HasPrefix(strings.TrimSpace(line), "//") {
				continue
			}
			if gpuiColourCall.MatchString(line) || gpuiHexColour.MatchString(line) {
				out = append(out, fmt.Sprintf("%s:%d: a colour value outside crates/fugue-kit/; add a theme token there", f, i+1))
			}
		}
	}
	return out, nil
}

// gpuiTodoViolations is rule 7: a TODO names the issue that tracks it, on the same line.
func gpuiTodoViolations(r repo) ([]string, error) {
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		for i, line := range strings.Split(src, "\n") {
			if gpuiTodoWord.MatchString(line) && !gpuiTodoIssue.MatchString(line) {
				out = append(out, fmt.Sprintf("%s:%d: a TODO without a FUG-<n> issue id", f, i+1))
			}
		}
	}
	return out, nil
}

// gpuiWantedLints are the workspace lints of rule 8, by table.
var gpuiWantedLints = []struct{ table, lint string }{
	{"rust", "unsafe_code"},
	{"clippy", "unwrap_used"},
	{"clippy", "expect_used"},
	{"clippy", "todo"},
	{"clippy", "unimplemented"},
	{"clippy", "dbg_macro"},
}

// lintLevel reads a lint's level, written as "deny" or as { level = "deny" }.
func lintLevel(v any) string {
	switch t := v.(type) {
	case string:
		return t
	case map[string]any:
		level, _ := t["level"].(string)
		return level
	}
	return ""
}

// gpuiLintViolations is rule 8: the workspace denies (unsafe_code: forbids) the lints, every crate opts
// in and only opts in, and an exception is narrow: an #[allow] on an item that says why, or clippy.toml.
func gpuiLintViolations(r repo) ([]string, error) {
	root, err := parseToml(r, gpuiRoot+"/Cargo.toml")
	if err != nil {
		return nil, err
	}
	var out []string
	ws, _ := root["workspace"].(map[string]any)
	lints, _ := ws["lints"].(map[string]any)
	for _, w := range gpuiWantedLints {
		want := "deny"
		if w.lint == "unsafe_code" {
			want = "forbid"
		}
		table, _ := lints[w.table].(map[string]any)
		if got := lintLevel(table[w.lint]); got != want {
			out = append(out, fmt.Sprintf("%s/Cargo.toml: [workspace.lints.%s] %s is %q, want %q", gpuiRoot, w.table, w.lint, got, want))
		}
	}
	crates, err := gpuiCrates(r)
	if err != nil {
		return nil, err
	}
	for _, c := range crates {
		if on, _ := c.lint["workspace"].(bool); !on || len(c.lint) != 1 {
			out = append(out, fmt.Sprintf("%sCargo.toml: [lints] must be exactly `workspace = true`", c.dir()))
		}
	}
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	for _, f := range files {
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		out = append(out, gpuiAllowProblems(f, src)...)
	}
	return append(out, gpuiClippyConfigProblems(r)...), nil
}

// gpuiAllowProblems flags an #[allow] of a rule 8 lint that is crate-wide (#![allow]) or says nothing
// about why: it needs a reason = "..." argument or a comment on the line above.
func gpuiAllowProblems(file, src string) []string {
	var out []string
	lines := strings.Split(src, "\n")
	for i, line := range lines {
		m := gpuiAllowLint.FindStringSubmatch(line)
		if m == nil || !gpuiLintName.MatchString(m[1]) {
			continue
		}
		switch {
		case strings.HasPrefix(strings.TrimSpace(line), "#!["):
			out = append(out, fmt.Sprintf("%s:%d: a crate-wide #![allow] of a workspace lint; put #[allow] on the item", file, i+1))
		case !strings.Contains(m[1], "reason") && (i == 0 || !strings.HasPrefix(strings.TrimSpace(lines[i-1]), "//")):
			out = append(out, fmt.Sprintf("%s:%d: an #[allow] of a workspace lint without a reason or a comment", file, i+1))
		}
	}
	return out
}

// gpuiClippyConfigProblems wants clippy.toml, when it loosens a lint for tests, to say why.
func gpuiClippyConfigProblems(r repo) []string {
	src, err := r.read(gpuiRoot + "/clippy.toml")
	if err != nil {
		return nil
	}
	if strings.Contains(src, "-in-tests") && !strings.Contains(src, "#") {
		return []string{gpuiRoot + "/clippy.toml: an allow-*-in-tests setting needs a comment saying why"}
	}
	return nil
}

func TestGPUIWorkspaceStructure(t *testing.T) {
	t.Parallel()
	rules := []struct {
		name  string
		check func(repo) ([]string, error)
		bad   string
		want  []string
	}{
		{"crate graph", gpuiGraphViolations, "gpui-graph-bad", []string{
			"crates/fugue-modules/session/Cargo.toml: fugue-modules/session may not depend on fugue-hostlink",
			"crates/fugue-modules/session/Cargo.toml: fugue-modules/session may not depend on fugue-modules/billing",
			"crates/fugue-kit/Cargo.toml: fugue-kit may not depend on fugue-store",
			"crates/fugue-store/Cargo.toml: fugue-store depends on \"fugue-ghost\", which is no crate of the workspace",
			"crates/fugue-rogue/Cargo.toml: crate \"fugue-rogue\" is not in the crate table",
		}},
		{"no gpui in hostlink", gpuiNoGPUIViolations, "gpui-nogpui-bad", []string{
			"fugue-hostlink depends on gpui;",
			"fugue-hostlink depends on gpui-component;",
			"fugue-hostlink depends on gpui-kit-assets;",
			"fugue-hostlink depends on gpui-platform;",
		}},
		{"rpc paths only in hostlink", gpuiRPCViolations, "gpui-rpc-bad", []string{
			"desktop-gpui/crates/fugue-store/src/lib.rs:3: an RPC path outside crates/fugue-hostlink/",
		}},
		{"file size", gpuiSizeViolations, "gpui-size-bad", []string{
			"desktop-gpui/crates/fugue-kit/src/big.rs has 401 lines, limit 400",
		}},
		{"crate doc", gpuiDocViolations, "gpui-doc-bad", []string{
			"fugue-kit/src/lib.rs: does not start with a //! crate doc",
			"fugue-store/src/lib.rs: the crate doc has no \"Owner:\" line with a value",
			"fugue-hostlink/src/lib.rs: the crate doc has no \"Callers:\" line with a value",
			"fugue-hostlink/src/lib.rs: the crate doc has no \"Purpose:\" line with a value",
			"fugue-app/src: no lib.rs or main.rs to hold the crate doc",
		}},
		{"no colours outside the kit", gpuiColourViolations, "gpui-colour-bad", []string{
			"crates/fugue-app/src/main.rs:5:", "crates/fugue-app/src/main.rs:6:", "crates/fugue-app/src/main.rs:7:",
			"crates/fugue-app/src/main.rs:8:", "crates/fugue-app/src/main.rs:9:", "crates/fugue-app/src/main.rs:10:",
		}},
		{"todos name an issue", gpuiTodoViolations, "gpui-todo-bad", []string{
			"crates/fugue-app/src/main.rs:2: a TODO without a FUG-<n> issue id",
			"crates/fugue-app/src/main.rs:4: a TODO without a FUG-<n> issue id",
		}},
		{"lints", gpuiLintViolations, "gpui-lints-bad", []string{
			"[workspace.lints.clippy] unwrap_used is \"warn\", want \"deny\"",
			"[workspace.lints.clippy] dbg_macro is \"\", want \"deny\"",
			"[workspace.lints.rust] unsafe_code is \"deny\", want \"forbid\"",
			"crates/fugue-kit/Cargo.toml: [lints] must be exactly `workspace = true`",
			"crates/fugue-store/Cargo.toml: [lints] must be exactly `workspace = true`",
			"crates/fugue-kit/src/lib.rs:4: a crate-wide #![allow] of a workspace lint",
			"crates/fugue-kit/src/lib.rs:8: an #[allow] of a workspace lint without a reason or a comment",
			"clippy.toml: an allow-*-in-tests setting needs a comment saying why",
		}},
	}
	for _, rule := range rules {
		t.Run(rule.name, func(t *testing.T) {
			t.Parallel()
			t.Run("repository", func(t *testing.T) {
				t.Parallel()
				got, err := rule.check(repo{root: repoRoot})
				if err != nil {
					t.Fatal(err)
				}
				expectNone(t, got)
			})
			t.Run("clean fixture", func(t *testing.T) {
				t.Parallel()
				got, err := rule.check(fixture("gpui-good"))
				if err != nil {
					t.Fatal(err)
				}
				expectNone(t, got)
			})
			t.Run("violations", func(t *testing.T) {
				t.Parallel()
				got, err := rule.check(fixture(rule.bad))
				if err != nil {
					t.Fatal(err)
				}
				expectViolations(t, got, rule.want...)
			})
		})
	}
}
