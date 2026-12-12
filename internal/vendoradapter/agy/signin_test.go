package agy

// FUG-129 evidence: the agy login command over the fake binary (success, a
// wrong code, the CLI's own cancel, a stop with its process tree) and the
// sign-in link check (only an https link to an allowlisted Google host reaches
// the app).

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
)

// The Fugue secrets the fake login refuses to see in its environment.
const (
	leakedVaultKeyEnv    = "FUGUE_VAULT_KEY=secret"
	leakedOuterSecretEnv = "FUGUE_TEST_OUTER_SECRET=secret"
)

// startFakeLogin starts the login over the fake with a host environment that
// carries Fugue secrets: the fake refuses to run if any reaches it.
func startFakeLogin(t *testing.T, configDir string) vendor.LoginRun {
	t.Helper()
	a := &Adapter{
		Binary:  fakeAgyBinary(t),
		HostEnv: []string{testPathEnv, leakedVaultKeyEnv, leakedOuterSecretEnv},
	}
	run, err := a.StartLogin(t.Context(), vendor.AccountHome{ConfigDir: configDir})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if _, err := run.Stop(t.Context()); err != nil {
			t.Errorf("stop the login: %v", err)
		}
		<-run.Done()
	})
	return run
}

// readLines returns what the app would see: every line up to the stream end.
func readLines(t *testing.T, run vendor.LoginRun) []string {
	t.Helper()
	var out []string
	for line := range run.Lines() {
		out = append(out, line)
	}
	<-run.Done()
	return out
}

// awaitPastePrompt reads lines until agy's paste prompt, the last it prints
// before it waits for the code.
func awaitPastePrompt(t *testing.T, run vendor.LoginRun) {
	t.Helper()
	readLinesUntil(t, run, fakeLoginPasteLine)
}

func TestAgyLoginCommandAcceptsAPastedCode(t *testing.T) {
	t.Parallel()
	cmd := (&Adapter{}).LoginCommand()
	if !cmd.AcceptsCode || cmd.NeedsTerminal {
		t.Fatalf("login command = %+v, want AcceptsCode without NeedsTerminal", cmd)
	}
	var _ vendor.LoginStarter = (*Adapter)(nil)
}

func TestAgyLoginArgsAreTheCLIsOwnLoginCommand(t *testing.T) {
	t.Parallel()
	if got := strings.Join(loginArgs(), " "); got != "acp --login" {
		t.Fatalf("login argv = %q, want %q", got, "acp --login")
	}
}

func TestAgyLoginRelaysTheLinkAndTheCodeEndsItWithSuccess(t *testing.T) {
	t.Parallel()
	run := startFakeLogin(t, "")
	awaitPastePrompt(t, run)
	if err := run.WriteCode(redact.NewSecret(fakeLoginCode)); err != nil {
		t.Fatal(err)
	}
	rest := readLines(t, run)
	if end := run.End(); !end.Ran || end.ExitCode != 0 {
		t.Fatalf("end = %+v, want a clean exit after the code", end)
	}
	if !containsTrimmed(rest, fakeLoginDoneLine) {
		t.Fatalf("lines after the code = %q, want the sign-in confirmation", rest)
	}
	for _, line := range rest {
		if strings.Contains(line, fakeLoginCode) {
			t.Fatalf("the code came back in the relayed lines: %q", line)
		}
	}
}

func containsTrimmed(lines []string, want string) bool {
	for _, line := range lines {
		if strings.TrimSpace(line) == want {
			return true
		}
	}
	return false
}

func TestAgyLoginRelaysTheGoogleLinkLineAndAgysPrompt(t *testing.T) {
	t.Parallel()
	run := startFakeLogin(t, "")
	var seen []string
	for line := range run.Lines() {
		seen = append(seen, line)
		if strings.TrimSpace(line) == fakeLoginPasteLine {
			break
		}
	}
	if !containsTrimmed(seen, fakeLoginLink) {
		t.Fatalf("lines = %q, want the Google sign-in link relayed", seen)
	}
	if !containsTrimmed(seen, loginLinkPrompt) {
		t.Fatalf("lines = %q, want agy's own prompt relayed", seen)
	}
}

func TestAgyLoginWrongCodeFailsWithAnExitCode(t *testing.T) {
	t.Parallel()
	run := startFakeLogin(t, "")
	awaitPastePrompt(t, run)
	if err := run.WriteCode(redact.NewSecret("not-the-code")); err != nil {
		t.Fatal(err)
	}
	lines := readLines(t, run)
	if end := run.End(); !end.Ran || end.ExitCode != 1 {
		t.Fatalf("end = %+v, want exit 1", end)
	}
	for _, line := range lines {
		if strings.Contains(line, "not-the-code") {
			t.Fatalf("the rejected code came back in the lines: %q", line)
		}
	}
}

func TestAgyLoginWithNoCodeIsCancelledByTheCLIWithExitOne(t *testing.T) {
	t.Parallel()
	run := startFakeLogin(t, "")
	awaitPastePrompt(t, run)
	if err := run.WriteCode(redact.NewSecret("")); err != nil {
		t.Fatal(err)
	}
	lines := readLines(t, run)
	if end := run.End(); !end.Ran || end.ExitCode != 1 {
		t.Fatalf("end = %+v, want exit 1", end)
	}
	if !containsTrimmed(lines, fakeLoginCancelLine) {
		t.Fatalf("lines = %q, want the CLI's own cancel line", lines)
	}
}

func TestAgyLoginStopEndsTheWholeProcessTree(t *testing.T) {
	t.Parallel()
	pidFile := filepath.Join(t.TempDir(), "child.pid")
	run := startFakeLogin(t, fakeLoginChildPrefix+pidFile)
	awaitPastePrompt(t, run)
	// The fake records its helper before it reads stdin, so the file exists once
	// the paste prompt has been seen only if it was written first: wait for it.
	testutil.Poll(t, "the fake to record its helper process", func() bool {
		_, err := os.Stat(pidFile)
		return err == nil
	})
	raw, err := os.ReadFile(filepath.Clean(pidFile))
	if err != nil {
		t.Fatal(err)
	}
	pid, err := strconv.Atoi(strings.TrimSpace(string(raw)))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := run.Stop(t.Context()); err != nil {
		t.Fatal(err)
	}
	<-run.Done()
	if end := run.End(); end.Ran {
		t.Fatalf("end = %+v, want a signal-ended process without an exit code", end)
	}
	testutil.Poll(t, "the helper process of the stopped login to be gone", func() bool { return processGone(pid) })
}

func TestAgyLoginWithAnUnusableBinaryIsATypedError(t *testing.T) {
	t.Parallel()
	a := &Adapter{Binary: filepath.Join(t.TempDir(), "missing-agy")}
	_, err := a.StartLogin(t.Context(), vendor.AccountHome{})
	if code := errcode.CodeOf(err); code != errcode.NotFound {
		t.Fatalf("StartLogin error = %v (%s), want not found", err, code)
	}
}

func TestAgyLoginWithholdsALinkThatFailsTheCheck(t *testing.T) {
	t.Parallel()
	for name, link := range map[string]string{
		"plain http":           "http://accounts.google.com/o/oauth2/auth?state=x",
		"another host":         "https://evil.example/o/oauth2/auth?state=x",
		"look-alike host":      "https://accounts.google.com.evil.example/o/oauth2/auth",
		"userinfo in the link": "https://accounts.google.com@evil.example/o/oauth2/auth",
		"a link with a space":  "https://accounts.google.com/o/oauth2/auth?state=a b",
		"another port":         "https://accounts.google.com:8443/o/oauth2/auth",
		"an oversized link":    "https://accounts.google.com/" + strings.Repeat("a", loginLinkMaxBytes),
		"a non-ASCII link":     "https://accounts.google.com/é",
		"a non-https protocol": "ftp://accounts.google.com/x",
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			run := startFakeLogin(t, fakeLoginLinkPrefix+link)
			lines := readLinesUntil(t, run, fakeLoginPasteLine)
			for _, line := range lines {
				if strings.Contains(line, urlMarker) {
					t.Fatalf("a line with a link reached the app: %q", line)
				}
			}
			if !containsTrimmed(lines, loginLinkRejected) {
				t.Fatalf("lines = %q, want the fixed rejection notice", lines)
			}
		})
	}
}

func readLinesUntil(t *testing.T, run vendor.LoginRun, last string) []string {
	t.Helper()
	var out []string
	for line := range run.Lines() {
		out = append(out, line)
		if strings.TrimSpace(line) == last {
			return out
		}
	}
	t.Fatalf("the login stream ended before the line %q", last)
	return nil
}

func TestAgyLoginWithholdsAnyOtherLineThatCarriesALink(t *testing.T) {
	t.Parallel()
	run := startFakeLogin(t, fakeLoginNoisePrefix+"see https://evil.example/help for more")
	lines := readLinesUntil(t, run, fakeLoginPasteLine)
	for _, line := range lines {
		if strings.Contains(line, "evil.example") {
			t.Fatalf("a stray link reached the app: %q", line)
		}
	}
	if !containsTrimmed(lines, fakeLoginLink) {
		t.Fatalf("lines = %q, want the valid sign-in link still relayed", lines)
	}
}

func TestLinkCheckOffersOnlyTheFirstValidLinkAfterThePrompt(t *testing.T) {
	t.Parallel()
	var c linkCheck
	steps := []struct {
		in   string
		want string
		keep bool
	}{
		{"https://accounts.google.com/before", "", false},
		{"  " + loginLinkPrompt + "  ", "  " + loginLinkPrompt + "  ", true},
		{"", "", true},
		{"a warning on stderr", "a warning on stderr", true},
		{"javascript:alert(1)", "javascript:alert(1)", true},
		{"see https://evil.example/help", loginLinkRejected, true},
		{"https://evil.example/second", "", false},
		{"  " + fakeLoginLink, "  " + fakeLoginLink, true},
		{"https://accounts.google.com/second", "", false},
		{fakeLoginPasteLine, fakeLoginPasteLine, true},
	}
	for _, s := range steps {
		got, keep := c.next(s.in)
		if keep != s.keep || (keep && got != s.want) {
			t.Fatalf("next(%q) = %q, %v; want %q, %v", s.in, got, keep, s.want, s.keep)
		}
	}
}

func TestIsSignInLinkAcceptsTheRecordedGoogleLink(t *testing.T) {
	t.Parallel()
	for _, link := range []string{
		fakeLoginLink,
		"https://accounts.google.com/o/oauth2/auth?access_type=offline&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&scope=a+b",
		"https://ACCOUNTS.GOOGLE.COM:443/o/oauth2/auth",
	} {
		if !isSignInLink(link) {
			t.Errorf("isSignInLink(%q) = false, want true", link)
		}
	}
}
