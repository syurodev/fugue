package app

// FUG-129 evidence: the agy login through the accounts service with the real
// agy adapter over a fake `agy` shell script. The sign-in is the CLI's own
// (`agy acp --login`): the host relays only the allowlisted Google link, writes
// the pasted code to the CLI's stdin once, supervises the process on cancel and
// timeout, and checks the account again when the process ends so quota follows.

import (
	"context"
	"log/slog"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/agy"
)

const (
	agyFakeCode     = "agy-fake-code-4/0SecretCodeValue"
	agyFakeState    = "AGYLINKSTATE"
	agyFakeLink     = "https://accounts.google.com/o/oauth2/auth?client_id=fake&state=" + agyFakeState
	agyLinkPrompt   = "Open this link in a browser to log in with Google:"
	agyPastePrompt  = "Then paste the authorization code, or the full URL of the page you land on, and press Enter:"
	agyRejectedText = "Fugue did not recognize the sign-in link agy printed. Cancel and try again."
	agyQuotaDoc     = `{"command":{"data":{"groups":[{"name":"Gemini Models","buckets":[` +
		`{"id":"weekly","window":"weekly","remaining_fraction":0.5,"reset_time":"2099-01-01T00:00:00Z"}]}]}}}`
)

// agyMode shapes the fake agy's login.
type agyMode int

const (
	agyWaits   agyMode = iota // waits for one line on stdin
	agyCancels                // waits for one line, then ends cancelled with exit 1
	agyHelper                 // waits, with a helper process in its group
)

// agyScript is a fake agy. Signed in means the marker file exists, which only a
// login that was given the right code creates. The quota command reads its stdin
// to the end first: the runner closes stdin only after it has read the process
// identity, so a command that exits at once could race that read. linkLine is
// the link line the login prints. The helper's pid is recorded so a test can
// prove the whole process tree is gone.
func agyScript(t *testing.T, dir, linkLine string, mode agyMode) string {
	t.Helper()
	marker := strconv.Quote(filepath.Join(dir, "signed-in"))
	helperPid := strconv.Quote(filepath.Join(dir, "helper.pid"))
	helper := ""
	if mode == agyHelper {
		helper = "\n  /bin/sleep 300 >/dev/null 2>&1 &\n  echo $! > " + helperPid
	}
	ending := `
  if IFS= read -r code; then
    if [ "$code" = ` + strconv.Quote(agyFakeCode) + ` ]; then : > ` + marker + `; exit 0; fi
    printf '%s\n' 'login failed: the code was not accepted'; exit 1
  fi
  printf '%s\n' 'login cancelled: no authorization code was entered'; exit 1
`
	if mode == agyCancels {
		// Waits for the pasted line like the real CLI, then ends cancelled whatever it was:
		// nothing here depends on how fast the process starts or exits.
		ending = `
  IFS= read -r code
  printf '%s\\n' 'login cancelled: no authorization code was entered'; exit 1
`
	}
	return writeLoginFakeCLI(t, `
case "$1" in
  --version) printf '%s\n' 1.5.10 ;;
  models)
    if [ -f `+marker+` ]; then printf '%s\n' model-a; exit 0; fi
    printf '%s\n' 'Error: Please sign in to view available models.' >&2; exit 1 ;;
  -p)
    while IFS= read -r _line; do :; done
    printf '%s\n' '`+agyQuotaDoc+`' ;;
  acp)`+helper+`
  printf '%s\n\n  %s\n\n%s\n\n' '`+agyLinkPrompt+`' '`+linkLine+`' '`+agyPastePrompt+`'`+ending+`
  ;;
esac
`)
}

type agyLoginRig struct {
	svc      *AccountsService
	accounts *vendor.Accounts
	loginClk *clock.Fake
	logs     *testutil.SyncBuffer
	tasks    *quotaTasks
	sub      *Subscription
	dir      string
}

func newAgyLoginRig(t *testing.T, linkLine string, mode agyMode) *agyLoginRig {
	t.Helper()
	f := newHubOnlyFixture(t)
	dir := t.TempDir()
	script := agyScript(t, dir, linkLine, mode)
	logs := &testutil.SyncBuffer{}
	logger := slog.New(slog.NewTextHandler(logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	adapter := &agy.Adapter{Binary: script, ListingDir: filepath.Join(dir, "listing")}
	accounts := vendor.NewAccounts(f.clock, []vendor.AccountVendor{{Name: VendorAGY, DirectQuota: true}})
	tasks := &quotaTasks{t: t}
	vendors := &VendorService{
		accounts: accounts, adapters: map[string]vendor.Adapter{VendorAGY: adapter},
		goTask: tasks.spawn, logger: logger,
	}
	loginClk := clock.NewFake(f.clock.Now())
	svc, err := newAccountsService(accounts, vendors, f.hub, accountsServiceDeps{
		Clock: loginClk,
		IDs:   ids.NewUUIDv7(loginClk, ids.CryptoRandom{}),
		GoTask: func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		},
		Logger: logger,
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if err := svc.CancelLogin(t.Context(), string(KindApp), VendorAGY); err != nil && errcode.CodeOf(err) != errcode.NotFound {
			t.Logf("cancel the agy login: %v", err)
		}
	})
	accounts.ObserveLogin(VendorAGY, vendor.LoginMissing)
	return &agyLoginRig{svc: svc, accounts: accounts, loginClk: loginClk, logs: logs, tasks: tasks, sub: subscribeLoginTopic(t, f), dir: dir}
}

func (r *agyLoginRig) start(t *testing.T) string {
	t.Helper()
	view, err := r.svc.StartLogin(t.Context(), string(KindApp), VendorAGY)
	if err != nil {
		t.Fatal(err)
	}
	return view.LoginID
}

// awaitPrompt reads login events until the relayed prompt has reached agy's
// paste prompt, its last line, and returns the whole prompt.
func (r *agyLoginRig) awaitPrompt(t *testing.T) string {
	t.Helper()
	for range loginEventBound {
		p := nextLoginProgress(t, r.sub)
		if strings.Contains(p.Prompt, agyPastePrompt) {
			return p.Prompt
		}
	}
	t.Fatal("no login event reached agy's paste prompt within the event bound")
	return ""
}

// loginEventBound bounds how many login events a test reads while it waits for
// one: every printed line is an event of its own, so the bound allows for
// agy's whole prompt with room to spare.
const loginEventBound = 64

// awaitSucceeded reads login events until the success outcome arrives and
// refuses a failure: the account check said signed in.
func (r *agyLoginRig) awaitSucceeded(t *testing.T) {
	t.Helper()
	for range loginEventBound {
		switch p := nextLoginProgress(t, r.sub); p.State {
		case LoginSucceeded:
			return
		case LoginFailed:
			t.Fatal("the login ended failed although the account check said signed in")
		}
	}
	t.Fatal("no succeeded event arrived within the event bound")
}

// awaitOutcome reads login events until the outcome arrives.
func (r *agyLoginRig) awaitOutcome(t *testing.T, outcome string) {
	t.Helper()
	for range loginEventBound {
		if p := nextLoginProgress(t, r.sub); p.State == outcome {
			return
		}
	}
	t.Fatalf("no %s event arrived within the event bound", outcome)
}

func (r *agyLoginRig) helperPid(t *testing.T) int {
	t.Helper()
	path := filepath.Join(r.dir, "helper.pid")
	testutil.Poll(t, "the fake to record its helper", func() bool {
		raw, err := os.ReadFile(filepath.Clean(path))
		return err == nil && strings.HasSuffix(string(raw), "\n")
	})
	raw, err := os.ReadFile(filepath.Clean(path))
	if err != nil {
		t.Fatal(err)
	}
	pid, err := strconv.Atoi(strings.TrimSpace(string(raw)))
	if err != nil {
		t.Fatal(err)
	}
	return pid
}

// pidGone reports whether pid no longer runs; a zombie waiting for init to
// reap it counts as gone.
func pidGone(pid int) bool {
	if syscall.Kill(pid, 0) != nil {
		return true
	}
	raw, err := os.ReadFile("/proc/" + strconv.Itoa(pid) + "/stat")
	if err != nil {
		return true
	}
	_, after, found := strings.Cut(string(raw), ") ")
	return found && strings.HasPrefix(after, "Z")
}

func (r *agyLoginRig) noSecretInLogs(t *testing.T) {
	t.Helper()
	logged := r.logs.String()
	for _, needle := range []string{agyFakeCode, agyFakeState, "accounts.google.com", "SecretCodeValue"} {
		if strings.Contains(logged, needle) {
			t.Fatalf("the logs carry the sign-in value %q", needle)
		}
	}
}

func TestAgyLoginRelaysTheLinkTakesTheCodeAndChecksTheAccountAgain(t *testing.T) {
	t.Parallel()
	r := newAgyLoginRig(t, agyFakeLink, agyWaits)
	loginID := r.start(t)
	prompt := r.awaitPrompt(t)
	if !strings.Contains(prompt, agyFakeLink) || !strings.Contains(prompt, agyLinkPrompt) {
		t.Fatalf("prompt = %q, want agy's prompt and the Google link", prompt)
	}
	if err := r.svc.SubmitLoginCode(t.Context(), string(KindApp), "cmd-agy-1", loginID, redact.NewSecret(agyFakeCode)); err != nil {
		t.Fatalf("SubmitLoginCode: %v", err)
	}
	r.awaitSucceeded(t)
	// The re-check after the process ended read the sign-in from the CLI itself,
	// and the quota read it starts brought the quota along.
	account, ok := r.accounts.Account(VendorAGY)
	if !ok || account.Login != vendor.LoginActive || account.State != vendor.AccountOK {
		t.Fatalf("account after the login = %+v, want signed in", account)
	}
	testutil.Poll(t, "the quota read after the login to reach the account", func() bool {
		acc, _ := r.accounts.Account(VendorAGY)
		return len(acc.Windows) == 1
	})
	r.tasks.wait()
	r.noSecretInLogs(t)
}

func TestAgyLoginCancelStopsTheProcessTree(t *testing.T) {
	t.Parallel()
	r := newAgyLoginRig(t, agyFakeLink, agyHelper)
	r.start(t)
	r.awaitPrompt(t)
	pid := r.helperPid(t)
	if err := r.svc.CancelLogin(t.Context(), string(KindApp), VendorAGY); err != nil {
		t.Fatal(err)
	}
	r.awaitOutcome(t, LoginCancelled)
	testutil.Poll(t, "the login's helper process to be gone after cancel", func() bool { return pidGone(pid) })
	if account, _ := r.accounts.Account(VendorAGY); account.Login == vendor.LoginActive {
		t.Fatalf("account = %+v: a cancelled login must not read signed in", account)
	}
	awaitLoginSlotCleared(t, r.svc, VendorAGY)
	r.noSecretInLogs(t)
}

func TestAgyLoginTimeoutStopsTheProcessTree(t *testing.T) {
	t.Parallel()
	r := newAgyLoginRig(t, agyFakeLink, agyHelper)
	r.start(t)
	r.awaitPrompt(t)
	pid := r.helperPid(t)
	if err := r.loginClk.BlockUntilPending(t.Context(), 1); err != nil {
		t.Fatal(err)
	}
	r.loginClk.Advance(LoginTimeout)
	r.awaitOutcome(t, LoginTimedOut)
	testutil.Poll(t, "the login's helper process to be gone after the timeout", func() bool { return pidGone(pid) })
	awaitLoginSlotCleared(t, r.svc, VendorAGY)
	r.noSecretInLogs(t)
}

func TestAgyLoginCancelledByTheCLIEndsFailedAndStaysSignedOut(t *testing.T) {
	t.Parallel()
	r := newAgyLoginRig(t, agyFakeLink, agyCancels)
	loginID := r.start(t)
	r.awaitPrompt(t)
	if err := r.svc.SubmitLoginCode(t.Context(), string(KindApp), "cmd-agy-cancel", loginID, redact.NewSecret("any-code")); err != nil {
		t.Fatalf("SubmitLoginCode: %v", err)
	}
	r.awaitOutcome(t, LoginFailed)
	// Exit 1 is no sign-in: the login fails without reading the account as signed in.
	account, _ := r.accounts.Account(VendorAGY)
	if account.Login == vendor.LoginActive {
		t.Fatalf("account = %+v, want not signed in", account)
	}
	awaitLoginSlotCleared(t, r.svc, VendorAGY)
}

func TestAgyLoginRejectedCodeFailsAndNeverReachesLogsOrTheRelay(t *testing.T) {
	t.Parallel()
	r := newAgyLoginRig(t, agyFakeLink, agyWaits)
	loginID := r.start(t)
	r.awaitPrompt(t)
	const wrong = "wrong-code-4/0NeverLogMe"
	if err := r.svc.SubmitLoginCode(t.Context(), string(KindApp), "cmd-agy-bad", loginID, redact.NewSecret(wrong)); err != nil {
		t.Fatalf("SubmitLoginCode: %v", err)
	}
	for range loginEventBound {
		p := nextLoginProgress(t, r.sub)
		if strings.Contains(p.Prompt, wrong) {
			t.Fatal("the relayed prompt carries the rejected code")
		}
		if p.State == LoginFailed {
			if strings.Contains(r.logs.String(), wrong) {
				t.Fatal("the logs carry the rejected code")
			}
			return
		}
	}
	t.Fatal("no failed outcome after a rejected code")
}

func TestAgyLoginNeverRelaysALinkThatIsNotAnAllowlistedGoogleLink(t *testing.T) {
	t.Parallel()
	for name, link := range map[string]string{
		"another host":  "https://evil.example/o/oauth2/auth?state=x",
		"plain http":    "http://accounts.google.com/o/oauth2/auth?state=x",
		"with userinfo": "https://accounts.google.com@evil.example/auth",
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			r := newAgyLoginRig(t, link, agyWaits)
			r.start(t)
			prompt := r.awaitPrompt(t)
			if strings.Contains(prompt, "://") {
				t.Fatalf("prompt = %q: a link that failed the check reached the app", prompt)
			}
			if !strings.Contains(prompt, agyRejectedText) {
				t.Fatalf("prompt = %q, want the fixed rejection notice", prompt)
			}
		})
	}
}
