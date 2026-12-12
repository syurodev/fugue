package sshconn

import (
	goparser "go/parser"
	"go/token"
	"os"
	"path/filepath"
	"reflect"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	testHome = "/home/alice"
	testUser = "alice"
)

func parse(t *testing.T, text string) ImportResult {
	t.Helper()
	return ParseSSHConfig([]byte(text), testHome, testUser)
}

func TestSSHE04ParsesTheSixKeywords(t *testing.T) {
	t.Parallel()
	res := parse(t, strings.Join([]string{
		"# a comment",
		"Host web",
		"  HostName web.example.internal",
		"  Port 2200",
		"  User deploy",
		"  IdentityFile ~/.ssh/web_key",
		"  ProxyJump jump@bastion.example.internal:2222,second",
		"",
	}, "\n"))
	want := []ImportCandidate{{
		Alias: "web", Host: "web.example.internal", Port: 2200, User: testSSHUser,
		KeyPath: testHome + "/.ssh/web_key", ProxyJump: "jump@bastion.example.internal:2222",
	}}
	if !reflect.DeepEqual(res.Candidates, want) || len(res.Issues) != 0 {
		t.Fatalf("result = %+v, want %+v", res, want)
	}
}

// Every directive that can run a command or redirect trust is ignored: its
// line changes nothing about the candidate (SSH-09).
func TestSSHE04IgnoredDirectivesChangeNothing(t *testing.T) {
	t.Parallel()
	base := parse(t, "Host h\n  HostName h.example.internal\n")
	if len(base.Candidates) != 1 {
		t.Fatalf("base = %+v", base)
	}
	for _, directive := range []string{
		"ProxyCommand touch /tmp/pwned", "LocalCommand touch /tmp/pwned", "PermitLocalCommand yes",
		"KnownHostsCommand /bin/true", "IdentityAgent /tmp/agent.sock", "RemoteCommand id", "ForwardAgent yes",
		"RequestTTY yes", "StrictHostKeyChecking no", "UserKnownHostsFile /dev/null", "ProxyUseFdpass yes",
		"CanonicalizeHostname yes", "SendEnv *", "PKCS11Provider /tmp/x.so", "Tag x",
	} {
		got := parse(t, "Host h\n  HostName h.example.internal\n  "+directive+"\n")
		if !reflect.DeepEqual(got, base) {
			t.Errorf("%q changed the result: %+v", directive, got)
		}
	}
}

func TestSSHE04MatchBlocksAreNotApplied(t *testing.T) {
	t.Parallel()
	res := parse(t, "Host a\n  HostName a.example.internal\nMatch host a exec \"touch /tmp/x\"\n  User evil\n  HostName evil.example.internal\nHost b\n  HostName b.example.internal\n")
	want := []ImportCandidate{
		{Alias: "a", Host: "a.example.internal", Port: 22},
		{Alias: "b", Host: "b.example.internal", Port: 22},
	}
	if !reflect.DeepEqual(res.Candidates, want) {
		t.Fatalf("candidates = %+v, want %+v", res.Candidates, want)
	}
}

func TestSSHE04WildcardPatternsAreSkipped(t *testing.T) {
	t.Parallel()
	res := parse(t, "Host *\n  User everyone\nHost *.example.com web-?\n  User wild\nHost keep !skip\n  HostName keep.example.internal\nHost two names\n")
	aliases := make([]string, 0, len(res.Candidates))
	for _, c := range res.Candidates {
		aliases = append(aliases, c.Alias)
		if c.User != "" {
			t.Errorf("%s inherited a wildcard block's user %q", c.Alias, c.User)
		}
	}
	if !reflect.DeepEqual(aliases, []string{"keep", "two", "names"}) {
		t.Fatalf("aliases = %v", aliases)
	}
}

func TestSSHE04HostileValuesAreRefusedByValidation(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct{ name, text, reason string }{
		{"hostname option", "Host h\n  HostName -oProxyCommand=touch\n", ReasonInvalidHost},
		{"hostname leading dash", "Host h\n  HostName -h\n", ReasonInvalidHost},
		{"user leading dash only", "Host h\n  User -x\n", ReasonInvalidUser},
		{"alias option", "Host -oProxyCommand=evil\n", ReasonInvalidHost},
		{"hostname percent", "Host h\n  HostName %h.evil\n", ReasonInvalidHost},
		{"hostname semicolon", "Host h\n  HostName a;b\n", ReasonInvalidHost},
		{"user option", "Host h\n  User -oProxyCommand=touch\n", ReasonInvalidUser},
		{"port too big", "Host h\n  Port 99999\n", ReasonInvalidPort},
		{"port text", "Host h\n  Port abc\n", ReasonInvalidPort},
		{"port zero", "Host h\n  Port 0\n", ReasonInvalidPort},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			res := parse(t, tc.text)
			if len(res.Candidates) != 0 {
				t.Fatalf("hostile entry became a candidate: %+v", res.Candidates)
			}
			if len(res.Issues) != 1 || res.Issues[0].Reason != tc.reason || res.Issues[0].Line != 1 {
				t.Fatalf("issues = %+v, want one %q at line 1", res.Issues, tc.reason)
			}
		})
	}
}

func TestSSHE04KeyPathExpansionAndDrop(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct{ value, want string }{
		{"~/.ssh/id", testHome + "/.ssh/id"},
		{"%d/.ssh/id_%u", testHome + "/.ssh/id_alice"},
		{"/abs/key", "/abs/key"},
		{"relative_key", ""},
		{"~other/key", ""},
	} {
		res := parse(t, "Host h\n  IdentityFile "+tc.value+"\n")
		if len(res.Candidates) != 1 || res.Candidates[0].KeyPath != tc.want {
			t.Errorf("IdentityFile %q = %+v, want key path %q", tc.value, res.Candidates, tc.want)
		}
		if tc.want == "" && (len(res.Issues) != 1 || res.Issues[0].Reason != ReasonInvalidKeyPath) {
			t.Errorf("IdentityFile %q issues = %+v", tc.value, res.Issues)
		}
	}
}

func TestSSHE04SyntaxVariants(t *testing.T) {
	t.Parallel()
	res := parse(t, "host=crlf\r\n  HOSTNAME = crlf.example.internal\r\n  port=2022\r\nHost \"quoted\" second\n  User first\n  User second\n  ProxyJump none\n# Host commented\n  # indented comment\n")
	if len(res.Candidates) != 3 || res.Candidates[0].Host != "crlf.example.internal" || res.Candidates[0].Port != 2022 {
		t.Fatalf("candidates = %+v", res.Candidates)
	}
	for _, c := range res.Candidates[1:] {
		if c.User != "first" || c.ProxyJump != "" {
			t.Errorf("%s = %+v; first value wins and ProxyJump none is dropped", c.Alias, c)
		}
	}
	if len(res.Issues) != 0 {
		t.Fatalf("issues = %+v", res.Issues)
	}
	if got := parse(t, "User orphan\nHostName orphan.example.internal\n"); len(got.Candidates) != 0 {
		t.Fatalf("directives before the first Host made a candidate: %+v", got)
	}
}

func TestSSHE04ParseRefusesOversizedFileAndLines(t *testing.T) {
	t.Parallel()
	big := ParseSSHConfig([]byte("Host h\n"+strings.Repeat("# x\n", MaxConfigFileBytes/4)), testHome, testUser)
	if len(big.Candidates) != 0 || len(big.Issues) != 1 || big.Issues[0].Reason != ReasonFileTooLarge {
		t.Fatalf("oversized = %+v", big)
	}
	long := ParseSSHConfig([]byte("Host a\nHost b\n# "+strings.Repeat("x", MaxConfigLineBytes)+"\nHost c\n"), testHome, testUser)
	if len(long.Candidates) != 0 || len(long.Issues) != 1 || long.Issues[0].Reason != ReasonLineTooLong || long.Issues[0].Line != 3 {
		t.Fatalf("long line = %+v", long)
	}
	edge := ParseSSHConfig([]byte("Host a\n#"+strings.Repeat("x", MaxConfigLineBytes-1)+"\n"), testHome, testUser)
	if len(edge.Candidates) != 1 || len(edge.Issues) != 0 {
		t.Fatalf("a 4096-byte line must pass: %+v", edge)
	}
}

// ---- file-level import ----

type sshTree struct {
	home string
	dir  string
}

func newSSHTree(t *testing.T) sshTree {
	t.Helper()
	home := t.TempDir()
	// The temp dir may itself sit behind a symlink; the importer resolves it.
	real, err := filepath.EvalSymlinks(home)
	if err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join(real, ".ssh")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	return sshTree{home: real, dir: dir}
}

func (s sshTree) write(t *testing.T, rel, text string) {
	t.Helper()
	p := filepath.Join(s.dir, rel)
	if err := os.MkdirAll(filepath.Dir(p), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(p, []byte(text), 0o600); err != nil {
		t.Fatal(err)
	}
}

func (s sshTree) importAll(t *testing.T) ImportResult {
	t.Helper()
	res, err := ImportConfig(t.Context(), testLogger(), s.home, testUser)
	if err != nil {
		t.Fatal(err)
	}
	return res
}

func aliasesOf(res ImportResult) []string {
	out := make([]string, 0, len(res.Candidates))
	for _, c := range res.Candidates {
		out = append(out, c.Alias)
	}
	return out
}

func TestSSHE04NothingRunsAndNothingIsWritten(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	marker := filepath.Join(t.TempDir(), "pwned")
	tree.write(t, "config", "Host h\n  HostName h.example.internal\n  ProxyCommand touch "+marker+"-proxy\n  LocalCommand touch "+marker+"-local\n  PermitLocalCommand yes\nMatch exec \"touch "+marker+"-match\"\n  User x\n  KnownHostsCommand touch "+marker+"-khc\n")
	res := tree.importAll(t)
	if len(res.Candidates) != 1 {
		t.Fatalf("candidates = %+v", res.Candidates)
	}
	entries, err := filepath.Glob(marker + "*")
	if err != nil || len(entries) != 0 {
		t.Fatalf("a directive ran a command: %v (%v)", entries, err)
	}
	left, err := filepath.Glob(filepath.Join(tree.dir, "*"))
	if err != nil || len(left) != 1 {
		t.Fatalf("import changed ~/.ssh: %v (%v)", left, err)
	}
}

func TestSSHE04IncludeFollowsOnlyFilesUnderSSHDir(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	outside := t.TempDir()
	if err := os.WriteFile(filepath.Join(outside, "leak"), []byte("Host leaked\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	tree.write(t, "conf.d/a.conf", "Host from-glob\n")
	tree.write(t, "extra", "Host from-relative\n")
	// A file that exists next to ~/.ssh: "../sibling" must still be refused.
	if err := os.WriteFile(filepath.Join(tree.home, "sibling"), []byte("Host sibling\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(outside, "leak"), filepath.Join(tree.dir, "sneaky")); err != nil {
		t.Fatal(err)
	}
	tree.write(t, "config", "Include extra conf.d/*.conf\nInclude "+filepath.Join(outside, "leak")+"\nInclude sneaky\nInclude ../sibling\nHost main\n")
	res := tree.importAll(t)
	got := aliasesOf(res)
	if !reflect.DeepEqual(got, []string{"from-relative", "from-glob", "main"}) {
		t.Fatalf("aliases = %v; includes outside ~/.ssh must be ignored", got)
	}
	var outsideIssues int
	for _, is := range res.Issues {
		if is.Reason == ReasonIncludeOutside {
			outsideIssues++
		}
	}
	if outsideIssues < 2 {
		t.Fatalf("issues = %+v, want the outside includes reported", res.Issues)
	}
}

func TestSSHE04IncludeLoopTerminates(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	tree.write(t, "config", "Include other\nHost one\n")
	tree.write(t, "other", "Include config\nInclude other\nHost two\n")
	res := tree.importAll(t)
	if !reflect.DeepEqual(aliasesOf(res), []string{"two", "one"}) {
		t.Fatalf("aliases = %v", aliasesOf(res))
	}
	loops := 0
	for _, is := range res.Issues {
		if is.Reason == ReasonIncludeLoop {
			loops++
		}
	}
	if loops != 2 {
		t.Fatalf("issues = %+v, want 2 include_loop", res.Issues)
	}
}

func TestSSHE04IncludeDepthAndFileLimits(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	// config -> l1 -> l2 -> l3 -> l4: depth 3 reads l1..l3 only.
	tree.write(t, "config", "Include l1\nHost d0\n")
	for i := 1; i <= 4; i++ {
		next := "Include l" + strconv.Itoa(i+1) + "\n"
		tree.write(t, "l"+strconv.Itoa(i), next+"Host d"+strconv.Itoa(i)+"\n")
	}
	got := aliasesOf(tree.importAll(t))
	if !reflect.DeepEqual(got, []string{"d3", "d2", "d1", "d0"}) {
		t.Fatalf("depth: aliases = %v, want d4 unreached", got)
	}

	flat := newSSHTree(t)
	var inc strings.Builder
	for i := range 12 {
		inc.WriteString("Include f" + strconv.Itoa(i) + "\n")
		flat.write(t, "f"+strconv.Itoa(i), "Host h"+strconv.Itoa(i)+"\n")
	}
	flat.write(t, "config", inc.String())
	res := flat.importAll(t)
	if len(res.Candidates) != MaxIncludeFiles-1 {
		t.Fatalf("file limit: %d candidates, want %d (main file counts)", len(res.Candidates), MaxIncludeFiles-1)
	}
	if last := res.Issues[len(res.Issues)-1]; last.Reason != ReasonIncludeFileLimit {
		t.Fatalf("issues = %+v", res.Issues)
	}
}

func TestSSHE04RefusalsNeverEchoFileContent(t *testing.T) {
	t.Parallel()
	const sentinel = "TOPSECRET-SENTINEL"
	for _, tc := range []struct{ name, text, want string }{
		{"oversized", "Host " + sentinel + "\n" + strings.Repeat("# "+sentinel+"\n", MaxConfigFileBytes/8), "line 0: file_too_large"},
		{"long line", "Host a\nHost b\n# " + sentinel + strings.Repeat("x", MaxConfigLineBytes) + "\n", "line 3: line_too_long"},
	} {
		tree := newSSHTree(t)
		tree.write(t, "config", tc.text)
		_, err := ImportConfig(t.Context(), testLogger(), tree.home, testUser)
		wantCode(t, err, errcode.SSHImportInvalid)
		if err.Error() == "" || !strings.Contains(err.Error(), tc.want) || strings.Contains(err.Error(), sentinel) || strings.Contains(err.Error(), tree.home) {
			t.Fatalf("%s: error = %q, want only %q", tc.name, err, tc.want)
		}
	}
}

func TestSSHE04MissingFilesImportNothing(t *testing.T) {
	t.Parallel()
	home := t.TempDir()
	if res, err := ImportConfig(t.Context(), testLogger(), home, testUser); err != nil || len(res.Candidates) != 0 {
		t.Fatalf("no ~/.ssh: %+v, %v", res, err)
	}
	tree := newSSHTree(t)
	if res, err := ImportConfig(t.Context(), testLogger(), tree.home, testUser); err != nil || len(res.Candidates) != 0 {
		t.Fatalf("no config: %+v, %v", res, err)
	}
	_, err := ImportConfig(t.Context(), testLogger(), "", testUser)
	wantCode(t, err, errcode.Unavailable)
}

func TestSSHE04ImporterNeverImportsOSExec(t *testing.T) {
	t.Parallel()
	files, err := filepath.Glob("*.go")
	if err != nil {
		t.Fatal(err)
	}
	fset := token.NewFileSet()
	for _, f := range files {
		if strings.HasSuffix(f, "_test.go") {
			continue
		}
		parsed, parseErr := goparser.ParseFile(fset, f, nil, goparser.ImportsOnly)
		if parseErr != nil {
			t.Fatal(parseErr)
		}
		for _, imp := range parsed.Imports {
			if imp.Path.Value == `"os/exec"` {
				t.Errorf("%s imports os/exec: nothing in sshconn may run a command", f)
			}
		}
	}
}

func FuzzParseSSHConfig(f *testing.F) {
	for _, seed := range []string{
		"Host a\n  HostName a.example.internal\n  Port 22\n  User u\n  IdentityFile ~/.ssh/k\n  ProxyJump j@h:1,x\n",
		"Host *\n  ProxyCommand sh -c 'id'\nMatch exec \"id\"\n  User x\n",
		"Host -oProxyCommand=id\n  HostName -oProxyCommand=id\n  User -x\n  Port 99999\n",
		"Include /etc/passwd\nHost \"q\n",
		"host=a\r\n hostname = b \r\n",
		strings.Repeat("Host h\n", 50),
	} {
		f.Add([]byte(seed))
	}
	f.Fuzz(func(t *testing.T, data []byte) {
		res := ParseSSHConfig(data, testHome, testUser)
		lines := strings.Count(string(data), "\n") + 1
		for _, c := range res.Candidates {
			assertCandidateValid(t, &c)
		}
		for _, is := range res.Issues {
			if is.Reason == "" || is.Line < 0 || is.Line > lines {
				t.Fatalf("bad issue %+v for %d lines", is, lines)
			}
		}
	})
}

// assertCandidateValid checks that nothing a candidate carries escaped the
// same validation Save applies.
func assertCandidateValid(t *testing.T, c *ImportCandidate) {
	t.Helper()
	if ValidateName(c.Alias) != nil || ValidateHost(c.Host) != nil || ValidatePort(c.Port) != nil {
		t.Fatalf("invalid candidate escaped validation: %+v", *c)
	}
	if c.User != "" && ValidateUser(c.User) != nil {
		t.Fatalf("invalid user escaped validation: %+v", *c)
	}
	if c.KeyPath != "" && ValidateKeyPath(c.KeyPath) != nil {
		t.Fatalf("invalid key path escaped validation: %+v", *c)
	}
	if c.ProxyJump != "" && !validJumpHop(c.ProxyJump) {
		t.Fatalf("invalid jump escaped validation: %+v", *c)
	}
}
