package workspace

import (
	"os"
	"path/filepath"
	"testing"
)

const (
	langFileMain   = "main.go"
	langFileSource = "package main\n"
	langLinkOut    = "link.txt"
	langAbsent     = "missing.go"
	langGitConfig  = ".git/config"
	langPolicyHdr  = "\n[policy]\n"
)

func TestLanguageConsentDefaultsToAskAndIsRemembered(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)

	got, err := f.svc.LanguageConsent(t.Context(), f.wsID)
	if err != nil || got != LanguageServersAsk {
		t.Fatalf("default consent = (%q, %v), want ask", got, err)
	}
	for _, tc := range []struct {
		allowed bool
		want    string
	}{{true, LanguageServersAllow}, {false, LanguageServersDeny}} {
		if err := f.svc.SetLanguageConsent(t.Context(), f.wsID, tc.allowed); err != nil {
			t.Fatalf("SetLanguageConsent(%v): %v", tc.allowed, err)
		}
		if got, err := f.svc.LanguageConsent(t.Context(), f.wsID); err != nil || got != tc.want {
			t.Fatalf("consent after set(%v) = (%q, %v), want %q", tc.allowed, got, err, tc.want)
		}
	}
	if _, err := f.svc.LanguageConsent(t.Context(), "no-such-workspace"); err == nil {
		t.Fatal("an unknown workspace has a consent")
	}
	if err := f.svc.SetLanguageConsent(t.Context(), "no-such-workspace", true); err == nil {
		t.Fatal("an unknown workspace took a consent")
	}
}

// TestSetLanguageConsentRefusesAPendingConfigurationChange pins that the
// consent write cannot accept an unreviewed out-of-band edit as a side effect.
func TestSetLanguageConsentRefusesAPendingConfigurationChange(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	appendConfig(t, f, langPolicyHdr+"approval_mode = \"full\"\n")
	if got := CodeOf(f.svc.SetLanguageConsent(t.Context(), f.wsID, true)); got != ErrConfigUnconfirmed {
		t.Fatalf("consent with a pending change = %q, want %q", got, ErrConfigUnconfirmed)
	}
}

// TestOutOfBandConsentEditNeedsConfirmation pins that a hand edit of the
// consent in fugue.toml is a policy change: it does not take effect until the
// user confirms it.
func TestOutOfBandConsentEditNeedsConfirmation(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	appendConfig(t, f, langPolicyHdr+"language_servers = \"allow\"\n")
	if got, err := f.svc.LanguageConsent(t.Context(), f.wsID); err != nil || got != LanguageServersAsk {
		t.Fatalf("an unconfirmed edit took effect: (%q, %v)", got, err)
	}
}

// appendConfig rewrites fugue.toml out of band, as a user with an editor
// would, with the fixture's root and the extra text.
func appendConfig(t *testing.T, f *fileReadFixture, text string) {
	t.Helper()
	base := "name = 'file-reads'\n\n[[roots]]\nname = '" + testMainRoot + "'\npath = '" + f.root + "'\naccess = 'rw'\n"
	testWriteFile(t, f.svc.paths.ConfigPath(f.wsID), []byte(base+text))
}

func TestLangResolveDocument(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	writeLocal(t, f.root, langFileMain, langFileSource)
	writeLocal(t, f.root, langGitConfig, "x\n")
	rootDir, err := filepath.EvalSymlinks(f.root)
	if err != nil {
		t.Fatal(err)
	}

	doc, err := f.svc.LangResolveDocument(t.Context(), f.wsID, "", langFileMain)
	if err != nil || doc.RootName != testMainRoot || doc.RootDir != rootDir || doc.Abs != filepath.Join(rootDir, langFileMain) {
		t.Fatalf("document = (%+v, %v)", doc, err)
	}
	for name, tc := range map[string]struct {
		root, path string
		want       Code
	}{
		"climb":        {testMainRoot, editEscapePath, ErrPathOutsideRoot},
		"symlink out":  {testMainRoot, langLinkOut, ErrPathOutsideRoot},
		"dot git":      {testMainRoot, langGitConfig, ErrPathDenied},
		"not there":    {testMainRoot, langAbsent, ErrFileNotFound},
		"unknown root": {"other", langFileMain, ErrRootInvalid},
	} {
		if _, err := f.svc.LangResolveDocument(t.Context(), f.wsID, tc.root, tc.path); CodeOf(err) != tc.want {
			t.Errorf("%s: code = %q, want %q", name, CodeOf(err), tc.want)
		}
	}
	if _, err := f.svc.LangResolveDocument(t.Context(), "no-such-workspace", "", langFileMain); err == nil {
		t.Fatal("an unknown workspace resolved a document")
	}
}

func TestClassifyLocationInsideTheRoot(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	inside := writeLocal(t, f.root, "pkg/util.go", langFileSource)
	rootDir, err := filepath.EvalSymlinks(f.root)
	if err != nil {
		t.Fatal(err)
	}
	place, err := f.svc.ClassifyLocation(t.Context(), f.wsID, inside)
	if err != nil || !place.Inside || place.RootName != testMainRoot || place.Path != "pkg/util.go" || place.Abs != filepath.Join(rootDir, "pkg", "util.go") {
		t.Fatalf("inside = (%+v, %v)", place, err)
	}
}

func TestClassifyLocationOutsideTheRoots(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	stdlib := writeLocal(t, t.TempDir(), "fmt/print.go", langFileSource)
	stdlibReal, err := filepath.EvalSymlinks(stdlib)
	if err != nil {
		t.Fatal(err)
	}
	place, err := f.svc.ClassifyLocation(t.Context(), f.wsID, stdlib)
	if err != nil || place.Inside || place.RootName != "" || place.Path != "" || place.Abs != stdlibReal {
		t.Fatalf("outside = (%+v, %v)", place, err)
	}
}

func TestClassifyLocationAppliesTheBlockListAndTheTextRule(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	home := t.TempDir()
	f.svc.homeDir = home
	cases := map[string]struct {
		path string
		want Code
	}{
		"relative":          {"main.go", ErrPathDenied},
		"parent reference":  {f.root + "/" + editEscapePath, ErrPathDenied},
		"NUL":               {f.root + "/a\x00b", ErrPathDenied},
		"not there":         {filepath.Join(f.outside, langAbsent), ErrFileNotFound},
		"git in root":       {writeLocal(t, f.root, ".git/HEAD", "ref\n"), ErrPathDenied},
		"git outside":       {writeLocal(t, t.TempDir(), "mod/"+langGitConfig, "x\n"), ErrPathDenied},
		"ssh key":           {writeLocal(t, home, ".ssh/id_ed25519", "key\n"), ErrPathDenied},
		"aws credentials":   {writeLocal(t, home, ".aws/credentials", "k\n"), ErrPathDenied},
		"fugue data":        {writeLocal(t, f.svc.paths.DataDir, "fugue.db", "db\n"), ErrPathDenied},
		"fugue home":        {writeLocal(t, f.svc.paths.FugueHome, "x.toml", "x\n"), ErrPathDenied},
		"binary in root":    {writeLocal(t, f.root, "bin.dat2", "a\x00b"), ErrNotText},
		"binary outside":    {writeLocal(t, t.TempDir(), "lib.so", "\x7fELF\x00"), ErrNotText},
		"a directory":       {f.outside, ErrFileNotFound},
		"symlink to secret": {symlinkTo(t, writeLocal(t, home, ".ssh/id_rsa", "key\n")), ErrPathDenied},
	}
	for name, tc := range cases {
		if _, err := f.svc.ClassifyLocation(t.Context(), f.wsID, tc.path); CodeOf(err) != tc.want {
			t.Errorf("%s: code = %q, want %q", name, CodeOf(err), tc.want)
		}
	}
	if _, err := f.svc.ClassifyLocation(t.Context(), "no-such-workspace", filepath.Join(f.root, langFileMain)); err == nil {
		t.Fatal("an unknown workspace classified a location")
	}
}

// symlinkTo makes a link in a fresh directory that points at target and
// returns the link; the block list judges the resolved target.
func symlinkTo(t *testing.T, target string) string {
	t.Helper()
	link := filepath.Join(t.TempDir(), "innocent.go")
	if err := os.Symlink(target, link); err != nil {
		t.Fatal(err)
	}
	return link
}

func TestClassifyLocationRefusesARootEscapeThroughASymlink(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	// link.txt lies in the root and points at ../outside/secret.txt: the
	// resolved path is outside, so it is classified as outside, not as a root
	// file reached through the link.
	place, err := f.svc.ClassifyLocation(t.Context(), f.wsID, filepath.Join(f.root, langLinkOut))
	if err != nil || place.Inside {
		t.Fatalf("a link out of the root = (%+v, %v), want an outside place", place, err)
	}
}
