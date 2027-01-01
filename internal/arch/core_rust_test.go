package arch

import (
	"path"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
)

// The structure rules of the Rust core workspace under core/ (FUG-567, ADR 0005).
// They read Cargo.toml and .rs files as text or TOML and never run cargo.
//
// Directory names under core/crates/ omit the fugue- prefix:
// rpc (fugue-rpc), proto (fugue-proto), hostd (fugue-hostd), mcp-bridge (fugue-mcp-bridge),
// platform (fugue-platform), crypto (fugue-crypto), storage (fugue-storage), vault (fugue-vault),
// vendorstore (fugue-vendorstore), urlpolicy (fugue-urlpolicy), transcript (fugue-transcript),
// process (fugue-process), vendor-contract (fugue-vendor-contract), claude (fugue-claude),
// secrets (fugue-secrets), secretstore (fugue-secretstore), shellrules (fugue-shellrules),
// workspace (fugue-workspace).
// secrets (fugue-secrets), secretstore (fugue-secretstore).
// process (fugue-process), imagehdr (fugue-imagehdr), remoteimage (fugue-remoteimage),
// login (fugue-login), interaction (fugue-interaction), approvalcard (fugue-approvalcard),
// uiactions (fugue-uiactions).
// snapshot (fugue-snapshot), memory (fugue-memory), workitems (fugue-workitems),
// sqlclassify (fugue-sqlclassify), environments (fugue-environments), database (fugue-database),
// imagework (fugue-imagework).

const (
	coreRoot       = "core"
	coreCratesDir  = coreRoot + "/crates/"
	coreRPC        = "rpc"
	coreProto      = "proto"
	coreHostd      = "hostd"
	coreMCPBridge  = "mcp-bridge"
	corePlatform   = "platform"
	coreCrypto     = "crypto"
	coreStorage    = "storage"
	coreVault      = "vault"
	coreVendor     = "vendorstore"
	coreURLPolicy  = "urlpolicy"
	coreTranscript = "transcript"
	coreProcess    = "process"
	coreVendorPort = "vendor-contract"
	coreClaude     = "claude"
	coreSecrets    = "secrets"
	coreSecStore   = "secretstore"
	coreShellRules = "shellrules"
	coreWorkspace  = "workspace"
	coreImageHdr   = "imagehdr"
	coreImageProxy = "remoteimage"
	coreLogin      = "login"
	coreAsk        = "interaction"
	coreCard       = "approvalcard"
	coreUIActions  = "uiactions"
	coreSnapshot   = "snapshot"
	coreMemory     = "memory"
	coreWorkItems  = "workitems"
	coreSQL        = "sqlclassify"
	coreEnvs       = "environments"
	coreDatabase   = "database"
	coreImageWork  = "imagework"
	coreFileLimit  = 400
)

func coreCrateTable() map[string][]string {
	return map[string][]string{
		coreRPC:        {},
		coreProto:      {},
		corePlatform:   {},
		coreCrypto:     {corePlatform},
		coreStorage:    {corePlatform},
		coreVault:      {corePlatform, coreCrypto, coreStorage},
		coreVendor:     {corePlatform, coreStorage, coreVault},
		coreURLPolicy:  {},
		coreTranscript: {corePlatform, coreURLPolicy},
		coreProcess:    {corePlatform},
		coreVendorPort: {corePlatform, coreProcess, coreTranscript},
		coreClaude:     {corePlatform, coreProcess, coreTranscript, coreVendorPort, coreShellRules},
		coreSecrets:    {corePlatform},
		coreSecStore:   {corePlatform, coreSecrets, coreStorage, coreVault},
		coreShellRules: {},
		coreWorkspace:  {corePlatform, coreStorage, coreShellRules, coreSecrets},
		coreHostd:      {coreRPC, coreProto, corePlatform, coreStorage, coreVault, coreVendor, coreTranscript, coreURLPolicy, coreImageProxy, coreSecStore, coreLogin, coreClaude, coreProcess, coreVendorPort, coreWorkspace, coreMemory, coreAsk, coreCard, coreSnapshot, coreWorkItems, coreDatabase, coreImageHdr, coreImageWork, coreUIActions},
		coreLogin:      {corePlatform},
		coreMCPBridge:  {coreRPC, coreProto, corePlatform},
		coreImageHdr:   {},
		coreImageWork:  {coreImageHdr},
		coreImageProxy: {corePlatform, coreURLPolicy, coreImageHdr},
		coreAsk:        {corePlatform},
		coreCard:       {corePlatform, coreAsk, coreShellRules},
		coreUIActions:  {corePlatform},
		coreSnapshot:   {corePlatform, coreTranscript, coreSecrets, coreWorkspace},
		coreMemory:     {corePlatform, coreStorage, coreSecrets, coreAsk},
		coreWorkItems:  {corePlatform, coreStorage, coreVault, coreURLPolicy},
		coreSQL:        {},
		coreEnvs:       {corePlatform},
		coreDatabase:   {corePlatform, coreStorage, coreVault, coreSecrets, coreSecStore, coreURLPolicy, coreSQL, coreEnvs},
	}
}

var (
	coreRPCDepName  = regexp.MustCompile(`\b(connectrpc[_-]build|connectrpc|buffa[_-]types|buffa|hyper[_-]util|hyper|http[_-]body[_-]util)\b`)
	coreRMCPDepName = regexp.MustCompile(`\brmcp\b`)
	coreSQLiteName  = regexp.MustCompile(`\b(rusqlite|libsqlite3[_-]sys)\b`)
	coreUnsafeWord  = regexp.MustCompile(`\bunsafe\b`)
	coreUnwrapCall  = regexp.MustCompile(`\.unwrap\s*\(`)
	coreExpectCall  = regexp.MustCompile(`\.expect\s*\(`)
	coreCfgTestAttr = regexp.MustCompile(`#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]`)
	coreMainFile    = regexp.MustCompile(`^core/crates/[^/]+/src/(main\.rs|bin/.+\.rs)$`)
	coreMainInstall = regexp.MustCompile(`(?m)^(async )?fn main\(\)[^{]*\{\s*fugue_platform::panics::install\(\);`)
	coreTodoTag     = regexp.MustCompile(`\bTODO\s*\(\s*FUG-\d+`)
)

func coreRustFiles(r repo) ([]string, error) {
	files, err := r.files(".rs")
	if err != nil {
		return nil, err
	}
	return slices.DeleteFunc(files, func(f string) bool {
		return !strings.HasPrefix(f, coreRoot+"/") || strings.HasPrefix(f, coreRoot+"/target/")
	}), nil
}

func coreCrates(r repo) ([]gpuiCrate, error) {
	return workspaceCrates(r, coreRoot, coreCratesDir)
}

func coreLayoutManifestProblems(manifests []string) []string {
	var out []string
	for _, f := range manifests {
		if f == coreRoot+"/Cargo.toml" {
			continue
		}
		rel, ok := strings.CutPrefix(f, coreCratesDir)
		if !ok {
			out = append(out, f+": a crate outside "+coreCratesDir)
			continue
		}
		if strings.HasPrefix(path.Dir(rel), "fugue-") {
			out = append(out, f+": crate directory name must not start with fugue- (ADR 0005)")
		}
	}
	return out
}

func coreRootSectionProblems(r repo) []string {
	root, err := parseToml(r, coreRoot+"/Cargo.toml")
	if err != nil {
		return nil
	}
	var out []string
	for _, section := range []string{"package", depsSection, devDepsSection, buildDepsSection} {
		if _, has := root[section]; has {
			out = append(out, coreRoot+"/Cargo.toml: the root manifest has a ["+section+"] section; it is a virtual workspace")
		}
	}
	return out
}

// coreRustLayoutViolations enforces ADR 0005 layout: crates live under core/crates/<name>,
// directory names omit the fugue- prefix, root is a virtual workspace, and no .rs lives outside crates/.
func coreRustLayoutViolations(r repo) ([]string, error) {
	manifests, err := workspaceManifests(r, coreRoot)
	if err != nil {
		return nil, err
	}
	out := coreLayoutManifestProblems(manifests)
	out = append(out, coreRootSectionProblems(r)...)
	files, err := coreRustFiles(r)
	if err != nil {
		return nil, err
	}
	for _, f := range files {
		if !strings.HasPrefix(f, coreCratesDir) {
			out = append(out, f+": a source file outside "+coreCratesDir)
		}
	}
	slices.Sort(out)
	return out, nil
}

// coreRustGraphViolations enforces the core workspace crate dependency graph.
func coreRustGraphViolations(r repo) ([]string, error) {
	crates, err := coreCrates(r)
	if err != nil {
		return nil, err
	}
	byName, byDir := map[string]gpuiCrate{}, map[string]gpuiCrate{}
	for _, c := range crates {
		byName[c.name] = c
		byDir[coreCratesDir+c.id] = c
	}
	table := coreCrateTable()
	var out []string
	for _, c := range crates {
		allowed, ok := table[c.id]
		if !ok {
			out = append(out, coreCratesDir+c.id+"/Cargo.toml: crate "+strconv.Quote(c.id)+" is not in the core crate table")
			continue
		}
		for _, dep := range c.deps {
			target, known := gpuiTarget(dep, byName, byDir)
			switch {
			case !known && strings.HasPrefix(dep.pkg, "fugue-"):
				out = append(out, coreCratesDir+c.id+"/Cargo.toml: "+c.id+" depends on unknown workspace crate "+strconv.Quote(dep.pkg))
			case !known:
				continue
			case target.id == coreHostd:
				out = append(out, coreCratesDir+c.id+"/Cargo.toml: nothing in the workspace may depend on fugue-hostd")
			case !slices.Contains(allowed, target.id):
				out = append(out, coreCratesDir+c.id+"/Cargo.toml: "+c.id+" may not depend on "+target.id+" (allowed: "+strings.Join(allowed, ", ")+")")
			}
		}
	}
	slices.Sort(out)
	return out, nil
}

func coreDepIsolationProblems(c gpuiCrate) []string {
	allowRPC := c.id == coreRPC || c.id == coreProto
	allowRMCP := c.id == coreMCPBridge
	allowSQLite := c.id == coreStorage
	var out []string
	for _, dep := range c.deps {
		if !allowSQLite && coreSQLiteName.MatchString(dep.pkg) {
			out = append(out, coreCratesDir+c.id+"/Cargo.toml: "+c.id+" may not depend on "+dep.pkg)
		}
		if !allowRPC && coreRPCDepName.MatchString(dep.pkg) {
			out = append(out, coreCratesDir+c.id+"/Cargo.toml: "+c.id+" may not depend on "+dep.pkg)
		}
		if !allowRMCP && coreRMCPDepName.MatchString(dep.pkg) {
			out = append(out, coreCratesDir+c.id+"/Cargo.toml: "+c.id+" may not depend on "+dep.pkg)
		}
	}
	return out
}

func coreFileIsolationProblems(file, crateID, src string) []string {
	allowRPC := crateID == coreRPC || crateID == coreProto
	allowRMCP := crateID == coreMCPBridge
	var out []string
	for i, raw := range strings.Split(src, "\n") {
		code := gpuiCodeOnly(raw)
		where := file + ":" + strconv.Itoa(i+1) + ": "
		if !allowRPC && coreRPCDepName.MatchString(code) {
			out = append(out, where+"connectrpc/buffa/hyper referenced outside crates/rpc or crates/proto")
		}
		if !allowRMCP && coreRMCPDepName.MatchString(code) {
			out = append(out, where+"rmcp referenced outside crates/mcp-bridge")
		}
	}
	return out
}

// coreRustIsolationViolations isolates connectrpc/buffa/hyper to rpc/proto, rmcp to mcp-bridge and
// the SQLite crates to storage, which re-exports rusqlite.
func coreRustIsolationViolations(r repo) ([]string, error) {
	crates, err := coreCrates(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, c := range crates {
		out = append(out, coreDepIsolationProblems(c)...)
	}
	files, err := coreRustFiles(r)
	if err != nil {
		return nil, err
	}
	for _, f := range files {
		rel, ok := strings.CutPrefix(f, coreCratesDir)
		if !ok {
			continue
		}
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		crateID := strings.SplitN(rel, "/", 2)[0]
		out = append(out, coreFileIsolationProblems(f, crateID, src)...)
	}
	slices.Sort(out)
	return out, nil
}

// coreRustSizeViolations enforces the 400-line cap on every .rs file under core/crates/.
func coreRustSizeViolations(r repo) ([]string, error) {
	files, err := coreRustFiles(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, f := range files {
		if !strings.HasPrefix(f, coreCratesDir) {
			continue
		}
		src, err := r.read(f)
		if err != nil {
			return nil, err
		}
		if n := strings.Count(src, "\n"); n > coreFileLimit {
			out = append(out, f+" has "+strconv.Itoa(n)+" lines, limit "+strconv.Itoa(coreFileLimit))
		}
	}
	slices.Sort(out)
	return out, nil
}

// coreRustDocViolations enforces the //! crate doc header on each crate's lib.rs or main.rs.
func coreRustDocViolations(r repo) ([]string, error) {
	crates, err := coreCrates(r)
	if err != nil {
		return nil, err
	}
	var out []string
	for _, c := range crates {
		found := false
		for _, entry := range []string{"lib.rs", "main.rs"} {
			src, err := r.read(coreCratesDir + c.id + "/src/" + entry)
			if err != nil {
				continue
			}
			found = true
			out = append(out, gpuiCrateDocProblems(coreCratesDir+c.id+"/src/"+entry, src)...)
		}
		if !found {
			out = append(out, coreCratesDir+c.id+"/src: no lib.rs or main.rs to hold the crate doc")
		}
	}
	slices.Sort(out)
	return out, nil
}

// coreRustTodoViolations requires every to-do comment to name a FUG-<n> issue ID.
func coreRustTodoViolations(r repo) ([]string, error) {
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
		for i, line := range strings.Split(src, "\n") {
			if gpuiTodoWord.MatchString(line) && !coreTodoTag.MatchString(line) && !gpuiTodoIssue.MatchString(line) {
				out = append(out, f+":"+strconv.Itoa(i+1)+": a TODO without a FUG-<n> issue id")
			}
		}
	}
	slices.Sort(out)
	return out, nil
}

// coreDevProfileProblems requires optimised dependencies in debug builds:
// unoptimised, a 32 MiB message takes seconds to pass through them, past the
// deadlines of the contract tests (FUG-570).
func coreDevProfileProblems(root map[string]any) []string {
	dev := tomlTable(tomlTable(tomlTable(tomlTable(root, "profile"), "dev"), "package"), "*")
	if level, ok := dev["opt-level"].(int64); !ok || level < 2 {
		return []string{coreRoot + "/Cargo.toml: [profile.dev.package.\"*\"] must set opt-level 2 or higher"}
	}
	return nil
}

// coreRustLintViolations checks workspace lints, exact `=` version pins, crate opt-in, and clippy.toml justification.
func coreRustLintViolations(r repo) ([]string, error) {
	root, err := parseToml(r, coreRoot+"/Cargo.toml")
	if err != nil {
		return nil, err
	}
	var out []string
	workspace := tomlTable(root, "workspace")
	lints := tomlTable(workspace, "lints")
	for _, w := range gpuiWantedLints() {
		if got := lintLevel(tomlTable(lints, w.table)[w.lint]); got != w.level {
			out = append(out, coreRoot+"/Cargo.toml: [workspace.lints."+w.table+"] "+w.lint+" is "+strconv.Quote(got)+", want "+strconv.Quote(w.level))
		}
	}
	out = append(out, coreDepPinProblems(tomlTable(workspace, depsSection))...)
	out = append(out, coreDevProfileProblems(root)...)
	crates, err := coreCrates(r)
	if err != nil {
		return nil, err
	}
	for _, c := range crates {
		if !tomlWorkspace(c.lint) || len(c.lint) != 1 {
			out = append(out, coreCratesDir+c.id+"/Cargo.toml: [lints] must be exactly `workspace = true`")
		}
	}
	if src, err := r.read(coreRoot + "/clippy.toml"); err == nil {
		if strings.Contains(src, "-in-tests") && !strings.Contains(src, "#") {
			out = append(out, coreRoot+"/clippy.toml: an allow-*-in-tests setting needs a comment saying why")
		}
	}
	slices.Sort(out)
	return out, nil
}

func coreDepPinProblems(deps map[string]any) []string {
	var out []string
	for name, spec := range deps {
		if version, check := externalDepVersion(spec); check && !strings.HasPrefix(version, "=") {
			out = append(out, coreRoot+"/Cargo.toml: [workspace.dependencies] "+name+" version "+strconv.Quote(version)+" must be pinned with '='")
		}
	}
	return out
}

func externalDepVersion(spec any) (string, bool) {
	switch v := spec.(type) {
	case string:
		return v, true
	case map[string]any:
		if tomlString(v, "path") != "" {
			return "", false
		}
		return tomlString(v, "version"), true
	default:
		return "", false
	}
}

type coreTestScope struct {
	isTestFile bool
	inTest     bool
	pending    bool
	depth      int
}

func (s *coreTestScope) step(code string) bool {
	if s.isTestFile {
		return true
	}
	lineInTest := s.inTest || s.pending
	if coreCfgTestAttr.MatchString(code) {
		s.pending = true
		lineInTest = true
	}
	if s.pending && strings.Contains(code, "{") {
		s.inTest = true
		s.pending = false
		s.depth = 0
	}
	if s.inTest {
		s.depth += strings.Count(code, "{") - strings.Count(code, "}")
		if s.depth <= 0 {
			s.inTest = false
			s.depth = 0
		}
	} else if s.pending && strings.Contains(code, ";") {
		s.pending = false
	}
	return lineInTest
}

func coreFileSafetyProblems(file, src string) []string {
	scope := coreTestScope{isTestFile: strings.Contains(file, "/tests/")}
	var out []string
	for i, raw := range strings.Split(src, "\n") {
		code := gpuiCodeOnly(raw)
		lineInTest := scope.step(code)
		where := file + ":" + strconv.Itoa(i+1) + ": "
		if !lineInTest && coreUnwrapCall.MatchString(code) {
			out = append(out, where+".unwrap( outside test code")
		}
		if coreUnsafeWord.MatchString(code) {
			out = append(out, where+"unsafe keyword is forbidden")
		}
		if coreExpectCall.MatchString(code) {
			out = append(out, where+".expect( is denied everywhere")
		}
	}
	return out
}

// coreRustSafetyViolations forbids unsafe code, .unwrap( outside test blocks, .expect( everywhere, and
// a binary whose main does not first install the panic hook that hides panic values.
func coreRustSafetyViolations(r repo) ([]string, error) {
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
		out = append(out, coreFileSafetyProblems(f, src)...)
		if coreMainFile.MatchString(f) && !coreMainInstall.MatchString(src) {
			out = append(out, f+": main must start with fugue_platform::panics::install()")
		}
	}
	slices.Sort(out)
	return out, nil
}

func coreRustRules() []gpuiRule {
	return []gpuiRule{
		{"layout", coreRustLayoutViolations, "core-rust-layout-bad", []string{
			"core/crates/fugue-bad/Cargo.toml: crate directory name must not start with fugue- (ADR 0005)",
			"core/tools/helper/Cargo.toml: a crate outside core/crates/",
			"core/Cargo.toml: the root manifest has a [package] section",
			"core/src/main.rs: a source file outside core/crates/",
		}},
		{"crate graph", coreRustGraphViolations, "core-rust-graph-bad", []string{
			"core/crates/rpc/Cargo.toml: rpc may not depend on proto",
			"core/crates/proto/Cargo.toml: nothing in the workspace may depend on fugue-hostd",
			"core/crates/rogue/Cargo.toml: crate \"rogue\" is not in the core crate table",
		}},
		{"dependency isolation", coreRustIsolationViolations, "core-rust-isolation-bad", []string{
			"core/crates/hostd/Cargo.toml: hostd may not depend on connectrpc",
			"core/crates/hostd/Cargo.toml: hostd may not depend on rmcp",
			"core/crates/hostd/Cargo.toml: hostd may not depend on hyper",
			"core/crates/hostd/Cargo.toml: hostd may not depend on hyper-util",
			"core/crates/hostd/Cargo.toml: hostd may not depend on http-body-util",
			"core/crates/hostd/Cargo.toml: hostd may not depend on rusqlite",
			"core/crates/hostd/Cargo.toml: hostd may not depend on libsqlite3-sys",
			"core/crates/hostd/src/main.rs:2: connectrpc/buffa/hyper referenced outside crates/rpc or crates/proto",
			"core/crates/hostd/src/main.rs:3: rmcp referenced outside crates/mcp-bridge",
			"core/crates/hostd/src/main.rs:4: connectrpc/buffa/hyper referenced outside crates/rpc or crates/proto",
			"core/crates/hostd/src/main.rs:5: connectrpc/buffa/hyper referenced outside crates/rpc or crates/proto",
		}},
		{"file size", coreRustSizeViolations, "core-rust-size-bad", []string{
			"core/crates/rpc/src/big.rs has 401 lines, limit 400",
		}},
		{"crate doc", coreRustDocViolations, "core-rust-doc-bad", []string{
			"core/crates/rpc/src/lib.rs: does not start with a //! crate doc",
			"core/crates/proto/src/lib.rs: the crate doc has no \"Owner:\" line with a value",
		}},
		{"todos name an issue", coreRustTodoViolations, "core-rust-todo-bad", []string{
			"core/crates/rpc/src/lib.rs:2: a TODO without a FUG-<n> issue id",
		}},
		{"lints", coreRustLintViolations, "core-rust-lints-bad", []string{
			"core/Cargo.toml: [workspace.lints.rust] unsafe_code is \"deny\", want \"forbid\"",
			"core/Cargo.toml: [workspace.lints.clippy] unwrap_used is \"warn\", want \"deny\"",
			"core/Cargo.toml: [workspace.dependencies] serde version \"1.0\" must be pinned with '='",
			"core/Cargo.toml: [profile.dev.package.\"*\"] must set opt-level 2 or higher",
			"core/crates/rpc/Cargo.toml: [lints] must be exactly `workspace = true`",
			"core/clippy.toml: an allow-*-in-tests setting needs a comment saying why",
		}},
		{"safety", coreRustSafetyViolations, "core-rust-safety-bad", []string{
			"core/crates/hostd/src/main.rs: main must start with fugue_platform::panics::install()",
			"core/crates/rpc/src/lib.rs:2: unsafe keyword is forbidden",
			"core/crates/rpc/src/lib.rs:3: .unwrap( outside test code",
			"core/crates/rpc/src/lib.rs:4: .expect( is denied everywhere",
			"core/crates/rpc/src/lib.rs:14: .unwrap( outside test code",
		}},
	}
}

func TestCoreRustWorkspaceStructure(t *testing.T) {
	t.Parallel()
	for _, rule := range coreRustRules() {
		t.Run(rule.name, func(t *testing.T) {
			t.Parallel()
			runRustRule(t, "core-rust-good", rule)
		})
	}
}
