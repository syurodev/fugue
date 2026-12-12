package sshconn

import (
	"os"
	"path/filepath"
	"reflect"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
)

// Delete from workspace A must neither name nor mutate-unasked a user that
// lives in workspace B; it only counts it, and still wants confirm.
const keptAlias = "kept"

func TestSSHDeleteHidesUsersOfOtherWorkspaces(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	g := f.save(newKey("g"))
	b := newWS("b", "ws-b")
	b.ProxyJumpID = g.ID
	inB := f.save(b)

	res, err := f.svc.Delete(t.Context(), g.ID, "ws-a", false)
	if err != nil || res.Deleted || res.HiddenUsers != 1 || len(res.Users) != 0 {
		t.Fatalf("Delete from ws-a = %+v, %v; want kept, 0 named users, 1 hidden", res, err)
	}
	// From ws-b the user is visible and named.
	res, err = f.svc.Delete(t.Context(), g.ID, "ws-b", false)
	if err != nil || res.Deleted || len(res.Users) != 1 || res.Users[0].ID != inB.ID || res.HiddenUsers != 0 {
		t.Fatalf("Delete from ws-b = %+v, %v", res, err)
	}
}

// A confirmed delete from another workspace clears B's jump and reseals it, so
// B still opens.
func TestSSHDeleteConfirmedResealsHiddenReferrers(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	g := f.save(newKey("g"))
	b := newWS("b", "ws-b")
	b.ProxyJumpID = g.ID
	inB := f.save(b)
	res, err := f.svc.Delete(t.Context(), g.ID, "ws-a", true)
	if err != nil || !res.Deleted || res.HiddenUsers != 1 {
		t.Fatalf("confirmed Delete = %+v, %v", res, err)
	}
	if got, getErr := f.svc.Get(t.Context(), inB.ID, "ws-b"); getErr != nil || got.ProxyJumpID != "" {
		t.Fatalf("referrer after delete = %+v, %v", got, getErr)
	}
}

func TestSSHDeleteCountsHiddenExternalUsers(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := f.save(newKey("a"))
	f.opts.Usage = fakeUsage{db: f.db, hidden: 2}
	f.svc = f.build()
	res, err := f.svc.Delete(t.Context(), c.ID, "", false)
	if err != nil || res.Deleted || res.HiddenUsers != 2 {
		t.Fatalf("Delete = %+v, %v; hidden users still need confirm", res, err)
	}
}

// The sealed jump must match the column: editing the column alone is caught.
func TestSSHJumpColumnIsCoveredBySeal(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	a := f.save(newKey("a"))
	b := f.save(newKey("b"))
	if _, err := f.db.ExecContext(t.Context(), `UPDATE ssh_configs SET proxy_jump_id = ? WHERE config_id = ?`, b.ID, a.ID); err != nil {
		t.Fatal(err)
	}
	_, err := f.svc.Get(t.Context(), a.ID, "")
	wantCode(t, err, errcode.Internal)
}

func TestSSHBindingIsUnambiguous(t *testing.T) {
	t.Parallel()
	x := binding("id", "workspace", "a:b", "c", "v1")
	y := binding("id", "workspace", "a", "b:c", "v1")
	if x.RecordType == y.RecordType {
		t.Fatalf("two different scope/name pairs share the record type %q", x.RecordType)
	}
	// And the seal really rejects a moved record.
	f := newFixture(t)
	c := newWS("n", "a:b")
	saved := f.save(c)
	if _, err := f.db.ExecContext(t.Context(), `UPDATE ssh_configs SET scope_id = 'a', name = 'b:n' WHERE config_id = ?`, saved.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := f.svc.Get(t.Context(), saved.ID, "a"); err == nil {
		t.Fatal("a record moved between scopes still opened")
	}
}

// A lock and unlock between a save's start and its apply step must not leave
// an UNTIL_RESTART secret behind.
func TestSSHE12LockUnlockDuringSaveDropsRAMSecret(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	hc := &hookClock{Clock: clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))}
	f.opts.Clock = hc
	f.svc = f.build()
	cfg := keyConfig("a")
	cfg.SaveMode = SaveUntilRestart
	hc.arm(func() {
		f.vault.Lock()
		cheapvault.Unlock(t, f.vault)
	})
	saved, err := f.saveSecret(&cfg, testPassphrase)
	if err != nil {
		t.Fatal(err)
	}
	if saved.HasSecret {
		t.Fatal("save reported a secret that a lock should have dropped")
	}
	if _, ok := f.memorySecret(saved.ID); ok {
		t.Fatal("an UNTIL_RESTART secret survived a lock and unlock during Save")
	}
}

// A failed commit of an update must delete the secret record the save created.
func TestSSHFailedCommitDeletesNewSecretRecord(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	cfg := keyConfig("a")
	cfg.SaveMode = SaveNever
	saved := f.save(&cfg)
	saved.SaveMode = SaveForever
	f.secrets.onPut = func() {
		if _, err := f.db.ExecContext(t.Context(), `DROP TABLE ssh_configs`); err != nil {
			t.Error(err)
		}
	}
	if _, err := f.saveSecret(&saved, testPassphrase); err == nil {
		t.Fatal("expected the commit to fail")
	}
	if n := f.secrets.count(); n != 0 {
		t.Fatalf("%d secret record(s) orphaned by a failed update", n)
	}
}

// ---- Include confinement ----

func TestSSHE04IncludeFIFODoesNotBlock(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	if err := syscall.Mkfifo(filepath.Join(tree.dir, "pipe"), 0o600); err != nil {
		t.Fatal(err)
	}
	tree.write(t, "config", "Include pipe\nHost after\n")
	res := tree.importAll(t)
	if !reflect.DeepEqual(aliasesOf(res), []string{"after"}) {
		t.Fatalf("aliases = %v", aliasesOf(res))
	}
	if len(res.Issues) != 1 || res.Issues[0].Reason != ReasonNotRegular {
		t.Fatalf("issues = %+v, want one not_regular_file", res.Issues)
	}
}

func TestSSHE04IncludeNeverGlobsOutsideSSHDir(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	outside := t.TempDir()
	for _, n := range []string{"a", "b"} {
		if err := os.WriteFile(filepath.Join(outside, n), []byte("Host leaked-"+n+"\n"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	tree.write(t, "config", "Include "+filepath.Join(outside, "*")+"\nInclude ../*\nHost "+keptAlias+"\n")
	res := tree.importAll(t)
	if !reflect.DeepEqual(aliasesOf(res), []string{keptAlias}) {
		t.Fatalf("aliases = %v; patterns outside ~/.ssh must not be expanded", aliasesOf(res))
	}
	if len(res.Issues) != 2 || res.Issues[0].Reason != ReasonIncludeOutside || res.Issues[1].Reason != ReasonIncludeOutside {
		t.Fatalf("issues = %+v", res.Issues)
	}
}

// A directory symlink inside ~/.ssh that points out, and a file symlink
// swapped to point out, are both refused when opened, not only when checked.
func TestSSHE04IncludeSymlinksCannotLeaveSSHDir(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	outside := t.TempDir()
	if err := os.WriteFile(filepath.Join(outside, "x"), []byte("Host leaked\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	tree.write(t, "good", "Host good\n")
	if err := os.Symlink(outside, filepath.Join(tree.dir, "dir")); err != nil {
		t.Fatal(err)
	}
	// "swap": the name was a regular file when the glob listed it, then it is
	// replaced by a link out; the open itself must refuse.
	if err := os.Symlink(filepath.Join(outside, "x"), filepath.Join(tree.dir, "swapped")); err != nil {
		t.Fatal(err)
	}
	tree.write(t, "config", "Include dir/*\nInclude swapped\nInclude good\n")
	res := tree.importAll(t)
	if !reflect.DeepEqual(aliasesOf(res), []string{"good"}) {
		t.Fatalf("aliases = %v", aliasesOf(res))
	}
}

// ~/.ssh/config may be a symlink into a dotfiles repository under home (stow
// does this); a target outside home is refused.
func TestSSHE04SymlinkedMainConfigMustStayUnderHome(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	dotfiles := filepath.Join(tree.home, "dotfiles")
	if err := os.MkdirAll(dotfiles, 0o700); err != nil {
		t.Fatal(err)
	}
	inside := filepath.Join(dotfiles, "ssh_config")
	if err := os.WriteFile(inside, []byte("Host from-dotfiles\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(inside, filepath.Join(tree.dir, "config")); err != nil {
		t.Fatal(err)
	}
	if got := aliasesOf(tree.importAll(t)); !reflect.DeepEqual(got, []string{"from-dotfiles"}) {
		t.Fatalf("aliases = %v; a dotfiles symlink under home must work", got)
	}

	outsideFile := filepath.Join(t.TempDir(), "dotfile")
	if err := os.WriteFile(outsideFile, []byte("Host leaked\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(filepath.Join(tree.dir, "config")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outsideFile, filepath.Join(tree.dir, "config")); err != nil {
		t.Fatal(err)
	}
	_, err := ImportConfig(t.Context(), testLogger(), tree.home, testUser)
	wantCode(t, err, errcode.SSHImportInvalid)
}

func TestSSHE04MainConfigSymlinkToFIFOIsRefusedWithoutBlocking(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	pipe := filepath.Join(tree.home, "pipe")
	if err := syscall.Mkfifo(pipe, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(pipe, filepath.Join(tree.dir, "config")); err != nil {
		t.Fatal(err)
	}
	_, err := ImportConfig(t.Context(), testLogger(), tree.home, testUser)
	wantCode(t, err, errcode.SSHImportInvalid)
}

// An Include that matches nothing because a symlink points out says so.
func TestSSHE04IncludeThroughOutwardSymlinkIsReported(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	outside := t.TempDir()
	if err := os.WriteFile(filepath.Join(outside, "x"), []byte("Host leaked\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(tree.dir, "dir")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(outside, "x"), filepath.Join(tree.dir, "file")); err != nil {
		t.Fatal(err)
	}
	tree.write(t, "config", "Include dir/*\nInclude file\nInclude missing/*\nHost "+keptAlias+"\n")
	res := tree.importAll(t)
	if !reflect.DeepEqual(aliasesOf(res), []string{keptAlias}) {
		t.Fatalf("aliases = %v", aliasesOf(res))
	}
	want := []ImportIssue{{Line: 1, Reason: ReasonIncludeNoMatch}, {Line: 2, Reason: ReasonIncludeNoMatch}}
	if !reflect.DeepEqual(res.Issues, want) {
		t.Fatalf("issues = %+v, want %+v (a plain missing include stays silent)", res.Issues, want)
	}
}

// ~/.ssh may itself be a link to a mounted or encrypted directory outside
// home; a plain config in it imports, and its relative Includes still work.
func TestSSHE04SSHDirLinkedOutsideHomeStillImports(t *testing.T) {
	t.Parallel()
	home := t.TempDir()
	realHome, err := filepath.EvalSymlinks(home)
	if err != nil {
		t.Fatal(err)
	}
	keys := filepath.Join(t.TempDir(), "keys")
	if setupErr := os.MkdirAll(keys, 0o700); setupErr != nil {
		t.Fatal(setupErr)
	}
	if setupErr := os.WriteFile(filepath.Join(keys, "config"), []byte("Include extra\nHost main\n"), 0o600); setupErr != nil {
		t.Fatal(setupErr)
	}
	if setupErr := os.WriteFile(filepath.Join(keys, "extra"), []byte("Host extra\n"), 0o600); setupErr != nil {
		t.Fatal(setupErr)
	}
	if setupErr := os.Symlink(keys, filepath.Join(realHome, ".ssh")); setupErr != nil {
		t.Fatal(setupErr)
	}
	res, err := ImportConfig(t.Context(), nil, realHome, testUser)
	if err != nil || !reflect.DeepEqual(aliasesOf(res), []string{"extra", "main"}) {
		t.Fatalf("result = %+v, %v", res, err)
	}
}

func TestSSHE04MainConfigOutsideHomeNamesItsReason(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	outside := filepath.Join(t.TempDir(), "dotfile")
	if err := os.WriteFile(outside, []byte("Host leaked\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(tree.dir, "config")); err != nil {
		t.Fatal(err)
	}
	_, err := ImportConfig(t.Context(), testLogger(), tree.home, testUser)
	wantCode(t, err, errcode.SSHImportInvalid)
	if !strings.Contains(err.Error(), ReasonMainOutsideHome) {
		t.Fatalf("error = %v, want reason %s", err, ReasonMainOutsideHome)
	}
}

// Symlink loops inside ~/.ssh cannot make a glob run away; the work is capped
// and the cap is reported.
func TestSSHE04IncludeGlobOverSymlinkLoopsIsBounded(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	linkLoops(t, tree)
	eight := strings.Repeat("*/", 7) + "*"
	nine := strings.Repeat("*/", 8) + "*"
	tree.write(t, "config", "Include "+eight+"\nInclude "+nine+"\nHost "+keptAlias+"\n")
	res := tree.importAll(t) // returns, instead of running away, because the glob is capped
	if !reflect.DeepEqual(aliasesOf(res), []string{keptAlias}) {
		t.Fatalf("aliases = %v", aliasesOf(res))
	}
	want := []ImportIssue{{Line: 1, Reason: ReasonIncludeMatchLimit}, {Line: 2, Reason: ReasonIncludePatternDepth}}
	if !reflect.DeepEqual(res.Issues, want) {
		t.Fatalf("issues = %+v, want %+v", res.Issues, want)
	}
}

func TestSSHE04IncludeMatchCountIsCapped(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	for i := range MaxIncludeMatches + 1 {
		tree.write(t, "conf.d/f"+strconv.Itoa(i), "Host h"+strconv.Itoa(i)+"\n")
	}
	tree.write(t, "config", "Include conf.d/*\nHost "+keptAlias+"\n")
	res := tree.importAll(t)
	if !reflect.DeepEqual(aliasesOf(res), []string{keptAlias}) || len(res.Issues) != 1 || res.Issues[0].Reason != ReasonIncludeMatchLimit {
		t.Fatalf("result = %+v", res)
	}
}

// Include loops must not use up the 8-file budget.
func TestSSHE04IncludeLoopsDoNotSpendTheFileBudget(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	var cfg strings.Builder
	for range 10 {
		cfg.WriteString("Include config\n")
	}
	for i := range MaxIncludeFiles - 1 {
		cfg.WriteString("Include f" + strconv.Itoa(i) + "\n")
		tree.write(t, "f"+strconv.Itoa(i), "Host h"+strconv.Itoa(i)+"\n")
	}
	tree.write(t, "config", cfg.String())
	if got := len(tree.importAll(t).Candidates); got != MaxIncludeFiles-1 {
		t.Fatalf("%d candidates, want %d: loops ate the budget", got, MaxIncludeFiles-1)
	}
}

func TestSSHE04IncludeOpenFailureThroughLinkIsReportedAsOutside(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	outside := filepath.Join(t.TempDir(), "x")
	if err := os.WriteFile(outside, []byte("Host leaked\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(tree.dir, "file")); err != nil {
		t.Fatal(err)
	}
	tree.write(t, "config", "Include fil*\nHost "+keptAlias+"\n")
	res := tree.importAll(t)
	if len(res.Issues) != 1 || res.Issues[0].Reason != ReasonIncludeOutside {
		t.Fatalf("issues = %+v, want include_outside_ssh_dir", res.Issues)
	}
}

// One budget covers every glob of an import: many cheap non-matching patterns
// add up until the rest are skipped and reported.
func TestSSHE04IncludeGlobBudgetIsSharedAcrossPatterns(t *testing.T) {
	t.Parallel()
	tree := newSSHTree(t)
	linkLoops(t, tree)
	const lines = 400
	var cfg strings.Builder
	for range lines {
		cfg.WriteString("Include */*/*/*/*/x\n")
	}
	cfg.WriteString("Host " + keptAlias + "\n")
	tree.write(t, "config", cfg.String())
	res := tree.importAll(t)
	if !reflect.DeepEqual(aliasesOf(res), []string{keptAlias}) {
		t.Fatalf("aliases = %v", aliasesOf(res))
	}
	if len(res.Issues) == 0 || len(res.Issues) >= lines {
		t.Fatalf("%d issues; want the early patterns to run and later ones to be skipped", len(res.Issues))
	}
	if res.Issues[0].Line == 1 {
		t.Fatal("the budget was spent by the first pattern; it should be shared across many")
	}
	for _, is := range res.Issues {
		if is.Reason != ReasonIncludeMatchLimit {
			t.Fatalf("issue %+v, want only include_match_limit", is)
		}
	}
}

// linkLoops adds the symlinks a -> . and b -> . to ~/.ssh.
func linkLoops(t *testing.T, tree sshTree) {
	t.Helper()
	for _, n := range []string{"a", "b"} {
		if err := os.Symlink(".", filepath.Join(tree.dir, n)); err != nil {
			t.Fatal(err)
		}
	}
}
