package arch

import (
	"fmt"
	"path"
	"regexp"
	"slices"
	"strconv"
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
	gpuiKitDir     = gpuiCratesDir + gpuiKit + "/"
	gpuiKit        = "ui-kit"
	gpuiStore      = "fugue-store"
	gpuiApp        = "fugue-app"
	gpuiHostlink   = "fugue-hostlink"
	gpuiNative     = "fugue-native"
	gpuiModules    = "fugue-modules/*"
	gpuiModulesDir = "fugue-modules/"
	gpuiFileLimit  = 400
	clippyTable    = "clippy"
	rustTable      = "rust"
	denyLevel      = "deny"
)

// gpuiCrateTable is the crate table: each crate, and the fugue crates it may
// depend on. A fugue-modules/<name> crate matches the fugue-modules/* row, and a
// dependency on any module is written fugue-modules/* in the allowed lists.
func gpuiCrateTable() map[string][]string {
	return map[string][]string{
		gpuiKit:      {},
		gpuiHostlink: {},
		gpuiStore:    {gpuiHostlink},
		gpuiNative:   {gpuiHostlink},
		gpuiModules:  {gpuiStore, gpuiKit},
		gpuiApp:      {gpuiModules, gpuiStore, gpuiNative, gpuiKit},
	}
}

// gpuiForbiddenInHostlink are the GPUI crates the hostlink must not depend on:
// it is the part of the client that runs without a window.
func gpuiForbiddenInHostlink() []string {
	return []string{"gpui", "gpui-component", "gpui-kit-assets", "gpui-platform"}
}

var (
	// An RPC path is built from "/fugue.<service>.v<n>.": any string that holds "/fugue." or names a
	// versioned fugue package belongs to the hostlink, whatever the version and however it is assembled.
	gpuiRPCPath = regexp.MustCompile(`/fugue\.|\bfugue\.[a-z]+\.v\d+`)
	// A colour value is a call that builds one. Hex literals are only colours inside such a call:
	// a bare 0x constant (a seed, a mask, a magic number) is not, so it is not flagged.
	gpuiColourCall = regexp.MustCompile(`\b(rgba?|hsla?|opaque_grey)\s*\(|\b(Hsla|Rgba)\s*\{|\b(Hsla|Rgba)::(try_)?from\s*\(`)
	gpuiNamedColor = regexp.MustCompile(`\b(red|black|white|blue|green|yellow|transparent_black)\s*\(\s*\)`)
	gpuiHexColour  = regexp.MustCompile(`(?i)\b\w*(rgb|hex|colou?r|hsl)\w*\s*\(\s*0x[0-9a-f]{6}(?:[0-9a-f]{2})?\b`)
	// A Kit control built or sized by hand, or a numeric radius: modules go through the ui-kit helpers and
	// the radius tokens instead. Matched on a line with its string literals and trailing comment removed.
	gpuiControlCall = regexp.MustCompile(`\b(Input|Textarea|Button|Select)::new\s*\(|\.input_h\s*\(|\.(large|small|xsmall)\s*\(\s*\)|\.with_size\s*\(|\.rounded\(\s*px\(\s*\d`)
	// A `use` of the Kit's raw control types or of `Sizable`, flat or grouped, with or without `as`; a glob import too.
	gpuiControlImport = regexp.MustCompile(`^` + gpuiVisibility + `use\s+gpui_component\b.*(\b(Input|Textarea|Button|Select|Sizable)\b|::\*)`)
	gpuiStringLit     = regexp.MustCompile(`"(?:[^"\\]|\\.)*"`)
	gpuiTodoWord      = regexp.MustCompile(`\bTODO\b`)
	gpuiTodoIssue     = regexp.MustCompile(`\bTODO\b.*\bFUG-\d+\b`)
	// An attribute that switches a lint off or expects it: allow, expect, or either inside cfg_attr.
	// The body may span lines and nest parentheses; it ends at the first ")]".
	gpuiAttribute = regexp.MustCompile(`(?s)#(!?)\[\s*(allow|expect|cfg_attr)\s*\((.*?)\)\s*\]`)
	gpuiLintName  = regexp.MustCompile(`\b(unwrap_used|expect_used|todo|unimplemented|dbg_macro|unsafe_code|warnings)\b|clippy::(all|restriction)\b`)
	gpuiOnModule  = regexp.MustCompile(`^(?:\s|#\[[^\]]*\])*(?:pub(?:\([^)]*\))?\s+)?mod\s`)
)

// gpuiDep is one dependency of a crate, as the structure rules need it.
type gpuiDep struct {
	pkg string // the crate it names: its package = "..." rename, else its key
	dir string // for a path dependency, the directory it points at, from the repository root
}

// gpuiCrate is one crates/<id>/Cargo.toml.
type gpuiCrate struct {
	id   string // path under crates/, e.g. "fugue-modules/session"
	name string // [package] name
	deps []gpuiDep
	lint map[string]any // the crate's [lints] table
}

func (c gpuiCrate) dir() string { return gpuiCratesDir + c.id + "/" }

func tomlTable(m map[string]any, key string) map[string]any {
	t, ok := m[key].(map[string]any)
	if !ok {
		return nil
	}
	return t
}

func tomlString(m map[string]any, key string) string {
	s, ok := m[key].(string)
	if !ok {
		return ""
	}
	return s
}

func tomlBool(m map[string]any, key string) bool {
	b, ok := m[key].(bool)
	return ok && b
}

// tomlDependencies collects the dependencies of every dependencies table in a
// manifest, whatever its section: [dependencies], [dev-dependencies],
// [build-dependencies], and the same under [target.<cfg>]. dir is the manifest's
// directory, from the repository root; workspace is the root's
// [workspace.dependencies], which a `dep.workspace = true` entry inherits from.
func tomlDependencies(m map[string]any, dir string, workspace map[string]any) []gpuiDep {
	var out []gpuiDep
	for key, v := range m {
		table, ok := v.(map[string]any)
		if !ok {
			continue
		}
		if key == "dependencies" || key == "dev-dependencies" || key == "build-dependencies" {
			for dep, spec := range table {
				out = append(out, resolveDependency(dep, spec, dir, workspace))
			}
			continue
		}
		out = append(out, tomlDependencies(table, dir, workspace)...)
	}
	return out
}

// resolveDependency names the crate an entry stands for. Cargo treats - and _ alike in names. A
// path dependency is resolved by the directory it points at, so renaming it cannot hide it.
func resolveDependency(key string, spec any, dir string, workspace map[string]any) gpuiDep {
	dep := gpuiDep{pkg: key}
	t, ok := spec.(map[string]any)
	if !ok {
		dep.pkg = strings.ReplaceAll(key, "_", "-")
		return dep
	}
	if tomlBool(t, "workspace") {
		if inherited, found := workspace[key]; found {
			return resolveDependency(key, inherited, gpuiRoot, nil)
		}
	}
	if p := tomlString(t, "package"); p != "" {
		dep.pkg = p
	}
	if p := tomlString(t, "path"); p != "" {
		dep.dir = path.Join(dir, p)
	}
	dep.pkg = strings.ReplaceAll(dep.pkg, "_", "-")
	return dep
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

// gpuiManifests lists the Cargo.toml files of the client, skipping a local build directory.
func gpuiManifests(r repo) ([]string, error) {
	files, err := r.files("Cargo.toml")
	if err != nil {
		return nil, err
	}
	return slices.DeleteFunc(files, func(f string) bool {
		return path.Base(f) != "Cargo.toml" || !strings.HasPrefix(f, gpuiRoot+"/") || strings.HasPrefix(f, gpuiRoot+"/target/")
	}), nil
}

// gpuiCrates lists the crates under desktop-gpui/crates/, by Cargo.toml.
func gpuiCrates(r repo) ([]gpuiCrate, error) {
	manifests, err := gpuiManifests(r)
	if err != nil {
		return nil, err
	}
	var workspace map[string]any
	if root, err := parseToml(r, gpuiRoot+"/Cargo.toml"); err == nil {
		workspace = tomlTable(tomlTable(root, "workspace"), "dependencies")
	}
	var out []gpuiCrate
	for _, f := range manifests {
		id, ok := strings.CutPrefix(f, gpuiCratesDir)
		if !ok {
			continue
		}
		m, err := parseToml(r, f)
		if err != nil {
			return nil, err
		}
		out = append(out, gpuiCrate{
			id:   path.Dir(id),
			name: tomlString(tomlTable(m, "package"), "name"),
			deps: tomlDependencies(m, path.Dir(f), workspace),
			lint: tomlTable(m, "lints"),
		})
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

// gpuiTarget finds the workspace crate a dependency stands for: by the directory a path dependency
// points at, else by the package name.
func gpuiTarget(dep gpuiDep, byName, byDir map[string]gpuiCrate) (gpuiCrate, bool) {
	if dep.dir != "" {
		c, ok := byDir[dep.dir]
		return c, ok
	}
	c, ok := byName[dep.pkg]
	return c, ok
}

// gpuiGraphViolations is rule 1: the fugue-to-fugue dependencies follow the crate
// table, and no crate exists outside it.
func gpuiGraphViolations(r repo) ([]string, error) {
	crates, err := gpuiCrates(r)
	if err != nil {
		return nil, err
	}
	byName, byDir := map[string]gpuiCrate{}, map[string]gpuiCrate{}
	for _, c := range crates {
		byName[c.name] = c
		byDir[strings.TrimSuffix(c.dir(), "/")] = c
	}
	table := gpuiCrateTable()
	var out []string
	for _, c := range crates {
		allowed, ok := table[gpuiTableRow(c.id)]
		if !ok {
			out = append(out, c.dir()+"Cargo.toml: crate "+strconv.Quote(c.id)+" is not in the crate table (kit, hostlink, store, modules/*, app)")
			continue
		}
		for _, dep := range c.deps {
			target, known := gpuiTarget(dep, byName, byDir)
			switch {
			case !known && (strings.HasPrefix(dep.pkg, "fugue-") || strings.Contains(dep.dir, "fugue-")):
				out = append(out, c.dir()+"Cargo.toml: "+c.id+" depends on "+strconv.Quote(dep.pkg+" "+dep.dir)+", which is no crate of the workspace")
			case !known:
				continue
			case !slices.Contains(allowed, gpuiTableRow(target.id)):
				out = append(out, c.dir()+"Cargo.toml: "+c.id+" may not depend on "+target.id+" (allowed: "+strings.Join(allowed, ", ")+")")
			}
		}
	}
	slices.Sort(out)
	return out, nil
}

// gpuiLayoutViolations is the shape of the tree: every crate sits under crates/, the root manifest is a
// virtual workspace (no package, no dependencies), and no source file lies outside crates/.
func gpuiLayoutViolations(r repo) ([]string, error) {
	manifests, err := gpuiManifests(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range manifests {
		if f != gpuiRoot+"/Cargo.toml" && !strings.HasPrefix(f, gpuiCratesDir) {
			out = append(out, f+": a crate outside "+gpuiCratesDir)
		}
	}
	if root, perr := parseToml(r, gpuiRoot+"/Cargo.toml"); perr == nil {
		for _, section := range []string{"package", "dependencies", "dev-dependencies", "build-dependencies"} {
			if _, has := root[section]; has {
				out = append(out, gpuiRoot+"/Cargo.toml: the root manifest has a ["+section+"] section; it is a virtual workspace")
			}
		}
	}
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	for _, f := range files {
		if !strings.HasPrefix(f, gpuiCratesDir) {
			out = append(out, f+": a source file outside "+gpuiCratesDir)
		}
	}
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
		for _, dep := range c.deps {
			if slices.Contains(gpuiForbiddenInHostlink(), dep.pkg) {
				out = append(out, c.dir()+"Cargo.toml: "+c.id+" depends on "+dep.pkg+"; the hostlink has no GPUI")
			}
		}
	}
	slices.Sort(out)
	return out, nil
}

// gpuiLineRule reports every line of every .rs file that match flags, except in files skip excludes.
func gpuiLineRule(r repo, skip func(file string) bool, flags func(line string) bool, message string) ([]string, error) {
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		if skip(f) {
			continue
		}
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		for i, line := range strings.Split(src, "\n") {
			if flags(line) {
				out = append(out, f+":"+strconv.Itoa(i+1)+": "+message)
			}
		}
	}
	return out, nil
}

// gpuiRPCViolations is rule 3: RPC paths such as /fugue.host.v1.HostService appear only in the hostlink.
func gpuiRPCViolations(r repo) ([]string, error) {
	return gpuiLineRule(r,
		func(f string) bool { return strings.HasPrefix(f, gpuiCratesDir+gpuiHostlink+"/") },
		gpuiRPCPath.MatchString,
		"an RPC path outside crates/"+gpuiHostlink+"/")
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
			out = append(out, f+" has "+strconv.Itoa(n)+" lines, limit "+strconv.Itoa(gpuiFileLimit))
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
				continue // Not every crate has both.
			}
			found = true
			out = append(out, gpuiCrateDocProblems(c.dir()+"src/"+entry, src)...)
		}
		if !found {
			out = append(out, c.dir()+"src: no lib.rs or main.rs to hold the crate doc")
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
			out = append(out, file+": the crate doc has no "+strconv.Quote(key)+" line with a value")
		}
	}
	return out
}

// gpuiColourViolations is rule 6: colour values live in ui-kit only.
func gpuiColourViolations(r repo) ([]string, error) {
	return gpuiLineRule(r,
		func(f string) bool { return strings.HasPrefix(f, gpuiKitDir) },
		func(line string) bool {
			if strings.HasPrefix(strings.TrimSpace(line), "//") {
				return false
			}
			return gpuiColourCall.MatchString(line) || gpuiNamedColor.MatchString(line) || gpuiHexColour.MatchString(line)
		},
		"a colour value outside crates/ui-kit/; add a theme token there")
}

// gpuiCodeOnly drops the string literals and the trailing // comment of a line.
func gpuiCodeOnly(line string) string {
	line = gpuiStringLit.ReplaceAllString(line, `""`)
	if i := strings.Index(line, "//"); i >= 0 {
		line = line[:i]
	}
	return line
}

// gpuiControlViolations is rule 9: the modules draw controls through the ui-kit helpers (FUG-401), so
// every control has the same height, radius and padding, and take radii from tokens. The Kit and fugue-app
// are exempt.
func gpuiControlViolations(r repo) ([]string, error) {
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		if !strings.HasPrefix(f, gpuiCratesDir+"fugue-modules/") {
			continue
		}
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		for _, line := range gpuiControlLines(src) {
			out = append(out, f+":"+strconv.Itoa(line)+": a control built or sized by hand, or a numeric radius; use the ui-kit helpers and radius tokens")
		}
	}
	return out, nil
}

// gpuiVisibility is what may stand before `use`: nothing, pub, or pub(crate), pub(super), pub(in path).
const gpuiVisibility = `(pub(\s*\([^)]*\))?\s+)?`

var gpuiUseStart = regexp.MustCompile(`^` + gpuiVisibility + `use\s`)

func gpuiIsUse(trimmed string) bool {
	return gpuiUseStart.MatchString(trimmed)
}

// gpuiControlLines returns the 1-based lines of src that break rule 9.
func gpuiControlLines(src string) []int {
	return gpuiFlaggedLines(src, gpuiControlCall, gpuiControlImport)
}

// gpuiFlaggedLines returns the 1-based lines of src that call matches, or that start a `use` statement
// imports matches. A `use` statement is read whole, from its first line to its `;`, so a grouped import over
// several lines is caught; its line is the first one.
func gpuiFlaggedLines(src string, call, imports *regexp.Regexp) []int {
	var out []int
	var stmt strings.Builder
	start := 0
	for i, raw := range strings.Split(src, "\n") {
		line := gpuiCodeOnly(raw)
		trimmed := strings.TrimSpace(line)
		if stmt.Len() == 0 && gpuiIsUse(trimmed) {
			start = i + 1
		}
		if stmt.Len() == 0 && start != i+1 {
			if call.MatchString(line) {
				out = append(out, i+1)
			}
			continue
		}
		stmt.WriteString(" " + trimmed)
		if strings.HasSuffix(trimmed, ";") {
			if imports.MatchString(strings.TrimSpace(stmt.String())) {
				out = append(out, start)
			}
			stmt.Reset()
		}
	}
	return out
}

// gpuiTodoViolations is rule 7: a to-do marker names the issue that tracks it, on the same line.
func gpuiTodoViolations(r repo) ([]string, error) {
	return gpuiLineRule(r,
		func(string) bool { return false },
		func(line string) bool { return gpuiTodoWord.MatchString(line) && !gpuiTodoIssue.MatchString(line) },
		"a TODO without a FUG-<n> issue id")
}

// gpuiWantedLint is a workspace lint of rule 8 and the level it must have.
type gpuiWantedLint struct{ table, lint, level string }

func gpuiWantedLints() []gpuiWantedLint {
	return []gpuiWantedLint{
		{rustTable, "unsafe_code", "forbid"},
		{clippyTable, "unwrap_used", denyLevel},
		{clippyTable, "expect_used", denyLevel},
		{clippyTable, "todo", denyLevel},
		{clippyTable, "unimplemented", denyLevel},
		{clippyTable, "dbg_macro", denyLevel},
	}
}

// lintLevel reads a lint's level, written as "deny" or as { level = "deny" }.
func lintLevel(v any) string {
	switch t := v.(type) {
	case string:
		return t
	case map[string]any:
		return tomlString(t, "level")
	}
	return ""
}

// gpuiLintViolations is rule 8: the workspace denies (unsafe_code: forbids) the lints, every crate opts
// in and only opts in, and an exception is narrow: an attribute on an item that says why, or clippy.toml.
func gpuiLintViolations(r repo) ([]string, error) {
	root, err := parseToml(r, gpuiRoot+"/Cargo.toml")
	if err != nil {
		return nil, err
	}
	var out []string
	lints := tomlTable(tomlTable(root, "workspace"), "lints")
	for _, w := range gpuiWantedLints() {
		if got := lintLevel(tomlTable(lints, w.table)[w.lint]); got != w.level {
			out = append(out, gpuiRoot+"/Cargo.toml: [workspace.lints."+w.table+"] "+w.lint+" is "+strconv.Quote(got)+", want "+strconv.Quote(w.level))
		}
	}
	crates, err := gpuiCrates(r)
	if err != nil {
		return nil, err
	}
	for _, c := range crates {
		if !tomlBool(c.lint, "workspace") || len(c.lint) != 1 {
			out = append(out, c.dir()+"Cargo.toml: [lints] must be exactly `workspace = true`")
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

// gpuiAllowProblems flags an attribute that allows or expects a rule 8 lint (or all of them, as
// warnings, clippy::all or clippy::restriction do) when it is crate-wide (#![...]), sits on a module,
// or says nothing about why: it needs a reason = "..." argument or a comment on the line above. It
// reads allow, expect and cfg_attr(..., allow(...)), also when the attribute spans lines.
func gpuiAllowProblems(file, src string) []string {
	var out []string
	lines := strings.Split(src, "\n")
	for _, m := range gpuiAttribute.FindAllStringSubmatchIndex(src, -1) {
		inner, kind, body := src[m[2]:m[3]], src[m[4]:m[5]], src[m[6]:m[7]]
		if !gpuiLintName.MatchString(body) || (kind == "cfg_attr" && !strings.Contains(body, "allow(") && !strings.Contains(body, "expect(")) {
			continue
		}
		start := strings.Count(src[:m[0]], "\n")
		where := file + ":" + strconv.Itoa(start+1) + ": "
		switch {
		case inner == "!":
			out = append(out, where+"a crate-wide #![allow] of a workspace lint; put #[allow] on the item")
		case gpuiOnModule.MatchString(src[m[1]:]):
			out = append(out, where+"an #[allow] of a workspace lint on a module; put it on the item")
		case !strings.Contains(body, "reason") && (start == 0 || !strings.HasPrefix(strings.TrimSpace(lines[start-1]), "//")):
			out = append(out, where+"an #[allow] of a workspace lint without a reason or a comment")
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

// gpuiRule is one structure rule, the fixture that breaks it and what it must report.
type gpuiRule struct {
	name  string
	check func(repo) ([]string, error)
	bad   string
	want  []string
}

func gpuiRules() []gpuiRule {
	return slices.Concat(gpuiManifestRules(), gpuiSourceRules())
}

// gpuiManifestRules are the rules that read Cargo.toml files.
func gpuiManifestRules() []gpuiRule {
	return []gpuiRule{
		{"crate graph", gpuiGraphViolations, "gpui-graph-bad", []string{
			"crates/fugue-modules/session/Cargo.toml: fugue-modules/session may not depend on fugue-hostlink",
			"crates/fugue-modules/session/Cargo.toml: fugue-modules/session may not depend on fugue-modules/billing",
			"crates/ui-kit/Cargo.toml: ui-kit may not depend on fugue-store",
			"crates/fugue-store/Cargo.toml: fugue-store depends on \"fugue-ghost",
			"crates/fugue-rogue/Cargo.toml: crate \"fugue-rogue\" is not in the crate table",
			"crates/fugue-app/Cargo.toml: fugue-app may not depend on fugue-hostlink",
			"crates/fugue-store/Cargo.toml: fugue-store may not depend on ui-kit",
		}},
		{"layout", gpuiLayoutViolations, "gpui-layout-bad", []string{
			"desktop-gpui/tools/helper/Cargo.toml: a crate outside desktop-gpui/crates/",
			"the root manifest has a [package] section",
			"the root manifest has a [dependencies] section",
			"desktop-gpui/src/main.rs: a source file outside desktop-gpui/crates/",
		}},
		{"no gpui in hostlink", gpuiNoGPUIViolations, "gpui-nogpui-bad", []string{
			"fugue-hostlink depends on gpui;",
			"fugue-hostlink depends on gpui-component;",
			"fugue-hostlink depends on gpui-kit-assets;",
			"fugue-hostlink depends on gpui-platform;",
			"fugue-hostlink depends on gpui;",
		}},
	}
}

// gpuiSourceRules are the rules that read .rs files.
func gpuiSourceRules() []gpuiRule {
	main := "crates/fugue-app/src/main.rs:"
	mod := "crates/fugue-modules/session/src/view.rs:"
	return []gpuiRule{
		{"rpc paths only in hostlink", gpuiRPCViolations, "gpui-rpc-bad", []string{
			"crates/fugue-store/src/lib.rs:3: an RPC path outside crates/fugue-hostlink/",
			"crates/fugue-store/src/lib.rs:4: an RPC path outside",
			"crates/fugue-store/src/lib.rs:5: an RPC path outside",
			"crates/fugue-store/src/lib.rs:6: an RPC path outside",
		}},
		{"allowlist names real proto methods", gpuiAllowlistViolations, "gpui-allowlist-bad", []string{
			"allowlist.rs: /fugue.host.v1.HostService/Extra is not a method declared in proto/",
			"allowlist.rs: /fugue.host.v1.HostService/Push is stream here but client-streaming or bidirectional in proto/",
			"allowlist.rs: /fugue.host.v1.HostService/Subscribe is unary here but stream in proto/",
			"allowlist.rs: the row for MISSING has no path constant",
			"allowlist.rs: cannot read the row rows_by_macro!(HELLO)",
		}},
		{"file size", gpuiSizeViolations, "gpui-size-bad", []string{
			"desktop-gpui/crates/ui-kit/src/big.rs has 401 lines, limit 400",
		}},
		{"crate doc", gpuiDocViolations, "gpui-doc-bad", []string{
			"ui-kit/src/lib.rs: does not start with a //! crate doc",
			"fugue-store/src/lib.rs: the crate doc has no \"Owner:\" line with a value",
			"fugue-hostlink/src/lib.rs: the crate doc has no \"Callers:\" line with a value",
			"fugue-hostlink/src/lib.rs: the crate doc has no \"Purpose:\" line with a value",
			"fugue-app/src: no lib.rs or main.rs to hold the crate doc",
		}},
		{"no colours outside the kit", gpuiColourViolations, "gpui-colour-bad", []string{
			main + "5:", main + "6:", main + "7:", main + "8:", main + "9:", main + "10:",
			main + "11:", main + "12:", main + "13:", main + "14:", main + "15:", main + "16:", main + "17:", main + "18:",
		}},
		{"controls through the kit helpers", gpuiControlViolations, "gpui-controls-bad", gpuiControlWant(mod)},
		{"animations only in the kit", gpuiMotionViolations, "gpui-motion-bad", gpuiMotionWant(mod)},
		{"every file is a declared module", gpuiModuleViolations, "gpui-modules-bad", gpuiModuleWant()},
		{"todos name an issue", gpuiTodoViolations, "gpui-todo-bad", []string{
			main + "2: a TODO without a FUG-<n> issue id",
			main + "4: a TODO without a FUG-<n> issue id",
		}},
		{"lints", gpuiLintViolations, "gpui-lints-bad", []string{
			"[workspace.lints.clippy] unwrap_used is \"warn\", want \"deny\"",
			"[workspace.lints.clippy] dbg_macro is \"\", want \"deny\"",
			"[workspace.lints.rust] unsafe_code is \"deny\", want \"forbid\"",
			"crates/ui-kit/Cargo.toml: [lints] must be exactly `workspace = true`",
			"crates/fugue-store/Cargo.toml: [lints] must be exactly `workspace = true`",
			"crates/ui-kit/src/lib.rs:4: a crate-wide #![allow] of a workspace lint",
			"crates/ui-kit/src/lib.rs:8: an #[allow] of a workspace lint without a reason or a comment",
			"crates/ui-kit/src/attrs.rs:3: an #[allow] of a workspace lint without a reason or a comment",
			"crates/ui-kit/src/attrs.rs:7: an #[allow] of a workspace lint without a reason or a comment",
			"crates/ui-kit/src/attrs.rs:12: an #[allow] of a workspace lint without a reason or a comment",
			"crates/ui-kit/src/attrs.rs:15: an #[allow] of a workspace lint without a reason or a comment",
			"crates/ui-kit/src/attrs.rs:18: an #[allow] of a workspace lint without a reason or a comment",
			"crates/ui-kit/src/attrs.rs:22: an #[allow] of a workspace lint on a module",
			"clippy.toml: an allow-*-in-tests setting needs a comment saying why",
		}},
	}
}

func TestGPUIWorkspaceStructure(t *testing.T) {
	t.Parallel()
	for _, rule := range gpuiRules() {
		t.Run(rule.name, func(t *testing.T) {
			t.Parallel()
			runGPUIRule(t, rule)
		})
	}
}

// runGPUIRule runs a rule over the repository, the shared clean fixture and its violating fixture.
func runGPUIRule(t *testing.T, rule gpuiRule) {
	t.Helper()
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
}

// gpuiControlFixtureLines are the lines of the gpui-controls-bad fixture that rule 9 flags: a path prefix, an
// `as` alias, a grouped import, Textarea, with_size, a numeric radius. Every other line of it (a string
// literal, a trailing comment, InputState, a radius token) must pass.
func gpuiControlFixtureLines() []int {
	return []int{2, 3, 8, 9, 10, 12, 13, 14, 15, 16, 17, 18, 19, 20}
}

func gpuiControlWant(file string) []string {
	want := make([]string, 0, len(gpuiControlFixtureLines()))
	for _, n := range gpuiControlFixtureLines() {
		want = append(want, file+strconv.Itoa(n)+": a control built or sized by hand")
	}
	return want
}

// TestGPUIControlRuleIsExact pins what rule 9 flags and what it allows, line by line.
func TestGPUIControlRuleIsExact(t *testing.T) {
	t.Parallel()
	src, err := fixture("gpui-controls-bad").read("desktop-gpui/crates/fugue-modules/session/src/view.rs")
	if err != nil {
		t.Fatal(err)
	}
	if got := gpuiControlLines(src); !slices.Equal(got, gpuiControlFixtureLines()) {
		t.Errorf("rule 9 flagged lines %v, want %v", got, gpuiControlFixtureLines())
	}
}
