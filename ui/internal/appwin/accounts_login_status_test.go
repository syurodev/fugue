package appwin

import (
	"context"
	"encoding/json"
	"image"
	"strings"
	"testing"
	"time"

	"gioui.org/io/input"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/accounts"
	"github.com/syurodev/fugue/ui/internal/hostconn"
	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/theme"
	"github.com/syurodev/fugue/ui/internal/vault"
	"github.com/syurodev/fugue/ui/internal/workspace"
)

// signedIn is a checked, logged-in claude account; tests change one field at a
// time to reach every other chip.
func signedIn(checkedAge time.Duration) client.Account {
	return client.Account{
		Vendor: client.VendorClaude, State: client.AccountStateOK, Login: client.AccountLoginLoggedIn,
		QuotaKnown: true, CLI: client.AccountCLIInstalled, CheckedAt: checkedAgo(checkedAge),
	}
}

// newAccountsCheckScreens builds the screens with a live accounts worker on ac
// and the given accounts delivered, the accounts slot open.
func newAccountsCheckScreens(t *testing.T, ac *fakeAppAccountsClient, accs []client.Account) *screens {
	t.Helper()
	m := hostconn.NewManager(&hostconn.Config{})
	sc := newScreens(m, &fakeFetcher{}, session.NewPoster(m.Client), workspace.NewMutator(func() workspace.MutatorClient { return nil }))
	sc.vault.ApplyStatus(vault.Status{State: client.VaultStateUnlocked, Revision: 1, Incarnation: testAccInc})
	w := accounts.NewWorker(func() accounts.Client { return ac }, nil)
	w.Start(t.Context())
	t.Cleanup(w.Stop)
	sc.accountsWorker = w
	ac.accounts = accs
	snap, err := json.Marshal(map[string]any{accountsKey: accs})
	if err != nil {
		t.Fatal(err)
	}
	sc.applyQuotaDelivery(hostconn.Update{
		Topic:    topicQuota,
		Snapshot: &client.Snapshot{Incarnation: testAccInc, Sequence: 1, State: snap},
	})
	openVisibleSlot(sc, SlotRef{Kind: KindAccounts})
	return sc
}

func awaitAccountsResult(t *testing.T, sc *screens) accounts.Result {
	t.Helper()
	select {
	case res := <-sc.accountsWorker.Results():
		sc.applyAccountsResults([]accounts.Result{res})
		return res
	case <-t.Context().Done():
		t.Fatalf("timed out waiting for an accounts result: %v", t.Context().Err())
	}
	return accounts.Result{}
}

func runAccountsFrames(t *testing.T, sc *screens, n int) {
	t.Helper()
	env := newInboxTestEnv(t)
	router := new(input.Router)
	for range n {
		runAppFrame(env, sc, router, image.Pt(shotWindowW, shotWindowH))
	}
}

func (f *fakeAppAccountsClient) checks() []string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]string(nil), f.checkCalls...)
}

// TestAccountLoginChipPicksTheFirstApplicableState covers FUG-127: one chip per
// card, and when several states apply the order is not installed, needs
// sign-in, paused, checking, couldn't check, signed in.
func TestAccountLoginChipPicksTheFirstApplicableState(t *testing.T) {
	t.Parallel()
	now := shotNow()
	reset := now.Add(95 * time.Minute).UTC().Format(time.RFC3339)
	missing := signedIn(time.Minute)
	missing.CLI, missing.State = client.AccountCLINotInstalled, client.AccountStateNeedsLogin
	needsLogin := signedIn(time.Minute)
	needsLogin.State, needsLogin.CheckFailed = client.AccountStateNeedsLogin, true
	paused := signedIn(time.Minute)
	paused.State, paused.PausedUntil, paused.CheckFailed = client.AccountStatePaused, reset, true
	fresh := client.Account{Vendor: client.VendorClaude, State: client.AccountStateUnknown, CLI: client.AccountCLIUnknown}
	failed := signedIn(3 * time.Hour)
	failed.CheckFailed = true
	timedOut := failed
	timedOut.CheckOutcome = client.CheckOutcomeTimedOut
	agySignedIn := client.Account{
		Vendor: client.VendorAGY, State: client.AccountStateOK, Login: client.AccountLoginLoggedIn,
		CLI: client.AccountCLIInstalled, CheckedAt: checkedAgo(time.Second), CheckOutcome: client.CheckOutcomeOK,
	}
	agySignedOut := agySignedIn
	agySignedOut.State, agySignedOut.Login = client.AccountStateNeedsLogin, client.AccountLoginLoggedOut

	tests := []struct {
		name               string
		acc                client.Account
		checking, checkErr bool
		text               string
		retry, signIn      bool
		hint               string
	}{
		{name: "not installed beats needs sign-in", acc: missing, text: chipNotInstalled, hint: "CLI was not found on PATH. Install it, then press Refresh."},
		{name: "needs sign-in beats a failed check", acc: needsLogin, text: chipNeedsSignIn, signIn: true},
		{name: "paused beats a failed check", acc: paused, text: "Paused · 1h35m"},
		{name: "first check running", acc: fresh, checking: true, text: chipChecking},
		{name: "first check not started yet", acc: fresh, text: chipChecking},
		{name: "first check failed", acc: fresh, checkErr: true, text: chipCouldntCheck, retry: true, hint: "Last known: not known."},
		{name: "failed check keeps the last known state", acc: failed, text: chipCouldntCheck, retry: true, hint: "Last known: signed in (3h ago)."},
		{name: "timed out words the 10 s limit", acc: timedOut, text: chipCouldntCheck, retry: true, hint: "CLI did not answer within 10s. Last known: signed in (3h ago)."},
		{name: "agy signed in is signed in, not couldn't check", acc: agySignedIn, text: chipSignedIn},
		{name: "agy signed out needs sign-in", acc: agySignedOut, text: chipNeedsSignIn, signIn: true},
		{name: "signed in", acc: signedIn(time.Minute), text: chipSignedIn},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			chip := accountLoginChip(&tc.acc, now, tc.checking, tc.checkErr)
			if chip.Tag.Text != tc.text || chip.Retry != tc.retry || chip.SignIn != tc.signIn {
				t.Fatalf("chip = %+v, want text %q retry=%v signIn=%v", chip, tc.text, tc.retry, tc.signIn)
			}
			if tc.hint == "" && chip.Hint != "" || !strings.Contains(chip.Hint, tc.hint) {
				t.Fatalf("hint = %q, want it to contain %q", chip.Hint, tc.hint)
			}
		})
	}
}

// TestAccountLoginChipStyles pins each chip to its kit variant: not installed,
// checking and couldn't check are neutral (checking with the spinner), needs
// sign-in is danger, paused is warning, signed in is success with a check.
func TestAccountLoginChipStyles(t *testing.T) {
	t.Parallel()
	now := shotNow()
	signed := accountLoginChip(&client.Account{State: client.AccountStateOK, CLI: client.AccountCLIInstalled, CheckedAt: checkedAgo(0)}, now, false, false).Tag
	if signed.Variant != kit.TagStatus || signed.Status != theme.StatusSuccess || signed.Icon != kit.IconCheck {
		t.Errorf("signed in tag = %+v, want a success status tag with the check icon", signed)
	}
	checking := accountLoginChip(&client.Account{State: client.AccountStateUnknown}, now, true, false).Tag
	if checking.Variant != kit.TagNeutral || !checking.Busy {
		t.Errorf("checking tag = %+v, want neutral with the spinner", checking)
	}
	for name, acc := range map[string]client.Account{
		"not installed":  {CLI: client.AccountCLINotInstalled},
		"couldn't check": {State: client.AccountStateOK, CheckFailed: true},
	} {
		if tag := accountLoginChip(&acc, now, false, false).Tag; tag.Variant != kit.TagNeutral || tag.Busy {
			t.Errorf("%s tag = %+v, want a plain neutral tag", name, tag)
		}
	}
	if tag := accountLoginChip(&client.Account{State: client.AccountStateNeedsLogin}, now, false, false).Tag; tag.Variant != kit.TagStatus || tag.Status != theme.StatusDanger {
		t.Errorf("needs sign-in tag = %+v, want danger", tag)
	}
}

// everyAccountShape lists the account fields a host can report, in every
// combination of state, CLI and check time.
func everyAccountShape() []client.Account {
	states := []string{"", client.AccountStateOK, client.AccountStatePaused, client.AccountStateNeedsLogin, client.AccountStateUnknown, "future"}
	clis := []string{"", client.AccountCLIUnknown, client.AccountCLIInstalled, client.AccountCLINotInstalled}
	checked := []string{"", checkedAgo(time.Minute)}
	out := make([]client.Account, 0, len(states)*len(clis)*len(checked))
	for _, state := range states {
		for _, cli := range clis {
			for _, at := range checked {
				out = append(out, client.Account{Vendor: client.VendorClaude, State: state, CLI: cli, CheckedAt: at})
			}
		}
	}
	return out
}

// TestEveryAccountStateHasAChipSoNoCardIsWithoutOne requires a chip text for
// every account shape, failed or not, while a check runs or not.
func TestEveryAccountStateHasAChipSoNoCardIsWithoutOne(t *testing.T) {
	t.Parallel()
	for _, acc := range everyAccountShape() {
		for bits := range 4 {
			acc.CheckFailed = bits&1 != 0
			busy := bits&2 != 0
			if chip := accountLoginChip(&acc, shotNow(), busy, !busy); chip.Tag.Text == "" {
				t.Fatalf("account %+v has no chip", acc)
			}
		}
	}
}

// TestCardShowsCheckedAge covers the muted "checked <age>" text of the card
// header, and its absence after a failed check, whose hint carries the age.
func TestCardShowsCheckedAge(t *testing.T) {
	t.Parallel()
	for age, want := range map[time.Duration]string{
		0: "checked just now", 45 * time.Second: "checked just now", 2 * time.Minute: "checked 2m ago",
		3 * time.Hour: "checked 3h ago", 50 * time.Hour: "checked 2d ago",
	} {
		acc := signedIn(age)
		if got := checkedLabel(&acc, shotNow()); got != want {
			t.Errorf("checkedLabel(%v ago) = %q, want %q", age, got, want)
		}
	}
	failed := signedIn(time.Hour)
	failed.CheckFailed = true
	if got := checkedLabel(&failed, shotNow()); got != "" {
		t.Errorf("failed check label = %q, want none", got)
	}
	if got := checkedLabel(&client.Account{}, shotNow()); got != "" {
		t.Errorf("never checked label = %q, want none", got)
	}
}

// TestEmptyQuotaRowsAreTextWithNoBar covers the two text rows that replace the
// grey striped bar, and that bars come back once windows exist.
func TestEmptyQuotaRowsAreTextWithNoBar(t *testing.T) {
	t.Parallel()
	env := newAccountsTestEnv(t, true, 1.0)
	v := newAccountsView()
	for name, acc := range map[string]client.Account{
		"direct quota, no windows yet": {Vendor: client.VendorClaude, QuotaKnown: true},
		"no quota signal":              {Vendor: client.VendorAGY},
	} {
		w := v.widgetsFor(acc.Vendor)
		if rows := layoutQuotaWindows(env, w, &acc, shotNow()); len(rows) != 1 || len(w.progress) != 0 || len(w.rowHover) != 0 {
			t.Errorf("%s: rows=%d bars=%d, want one text row and no bar", name, len(rows), len(w.progress))
		}
	}
	withData := client.Account{Vendor: client.VendorCodex, QuotaKnown: true, Windows: []client.QuotaWindow{{Name: testWinFiveHour, Utilization: 0.4}, {Name: testWinSevenDay, Utilization: 0.2}}}
	w := v.widgetsFor(withData.Vendor)
	if layoutQuotaWindows(env, w, &withData, shotNow()); len(w.progress) != 2 {
		t.Errorf("bars = %d, want one per window", len(w.progress))
	}
}

// TestPaneChecksAllVendorsOnOpenOnlyWhenTheLastCheckIsOlderThan60s covers the
// open rule: stale checks run once for every vendor when the pane opens; fresh
// ones do not run; and a failed check does not loop on later frames.
func TestPaneChecksAllVendorsOnOpenOnlyWhenTheLastCheckIsOlderThan60s(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name  string
		age   time.Duration
		check bool
	}{
		{"59 seconds is fresh", 59 * time.Second, false},
		{"61 seconds is stale", 61 * time.Second, true},
		{"five minutes is stale", 5 * time.Minute, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			ac := &fakeAppAccountsClient{inc: testAccInc}
			sc := newAccountsCheckScreens(t, ac, []client.Account{signedIn(tc.age)})
			runAccountsFrames(t, sc, 1)
			if sc.accountsView.refreshing != tc.check {
				t.Fatalf("refreshing after open = %v, want %v", sc.accountsView.refreshing, tc.check)
			}
			if !tc.check {
				runAccountsFrames(t, sc, 3)
				if got := ac.checks(); len(got) != 0 {
					t.Fatalf("host saw checks %v for a fresh pane, want none", got)
				}
				return
			}
			awaitAccountsResult(t, sc)
			// The check answered with the same old time, as a failed check does:
			// later frames of the open pane must not ask again.
			runAccountsFrames(t, sc, 3)
			if got := ac.checks(); len(got) != 1 || got[0] != "" {
				t.Fatalf("host saw checks %q, want one check of every vendor", got)
			}
		})
	}
}

// TestRefreshChecksAllVendorsKeepsOldChipsAndSpinsUntilTheAnswer covers the
// Refresh icon: it checks every vendor, spins while the check runs, and the
// old chips stay until the host answers.
func TestRefreshChecksAllVendorsKeepsOldChipsAndSpinsUntilTheAnswer(t *testing.T) {
	t.Parallel()
	ac := &fakeAppAccountsClient{inc: testAccInc, hold: make(chan struct{})}
	t.Cleanup(func() { close(ac.hold) })
	before := signedIn(time.Second)
	sc := newAccountsCheckScreens(t, ac, []client.Account{before})
	runAccountsFrames(t, sc, 1)
	if sc.accountsView.refreshing {
		t.Fatal("a fresh pane must not check on open")
	}
	acts := slotHeaderActions(sc, SlotRef{Kind: KindAccounts})
	if len(acts) != 1 || acts[0].props.Busy {
		t.Fatalf("idle refresh action = %+v, want not busy", acts)
	}
	acts[0].onClick()
	acts = slotHeaderActions(sc, SlotRef{Kind: KindAccounts})
	if !sc.accountsView.refreshing || !acts[0].props.Busy {
		t.Fatal("Refresh must spin while the check runs")
	}
	got, _ := sc.accounts.Account(client.VendorClaude)
	if chip := accountLoginChip(&got, shotNow(), true, false); chip.Tag.Text != chipSignedIn {
		t.Fatalf("chip while checking = %q, want the old chip", chip.Tag.Text)
	}
	after := signedIn(0)
	after.Login, after.State = client.AccountLoginLoggedOut, client.AccountStateNeedsLogin
	ac.mu.Lock()
	ac.accounts = []client.Account{after}
	ac.mu.Unlock()
	ac.hold <- struct{}{}
	awaitAccountsResult(t, sc)
	if sc.accountsView.refreshing {
		t.Fatal("refreshing must end when the host answers")
	}
	got, _ = sc.accounts.Account(client.VendorClaude)
	if chip := accountLoginChip(&got, shotNow(), false, false); chip.Tag.Text != chipNeedsSignIn {
		t.Fatalf("chip after the check = %q, want Needs sign-in", chip.Tag.Text)
	}
	if calls := ac.checks(); len(calls) != 1 || calls[0] != "" {
		t.Fatalf("host saw checks %q, want one check of every vendor", calls)
	}
}

// TestRetryChecksOnlyThatVendor covers the Retry button of a Couldn't check
// card: one vendor is checked, the button shows busy meanwhile, and a failed
// first check still leaves a chip with Retry.
func TestRetryChecksOnlyThatVendor(t *testing.T) {
	t.Parallel()
	ac := &fakeAppAccountsClient{inc: testAccInc, hold: make(chan struct{})}
	t.Cleanup(func() { close(ac.hold) })
	failed := signedIn(3 * time.Hour)
	failed.CheckFailed = true
	sc := newAccountsCheckScreens(t, ac, []client.Account{failed})
	sc.requestCheckVendor(client.VendorClaude)
	sc.requestCheckVendor(client.VendorClaude)
	if !sc.accountsView.checking[client.VendorClaude] || sc.accountsView.refreshing {
		t.Fatalf("checking=%v refreshing=%v, want only the vendor's own check running", sc.accountsView.checking, sc.accountsView.refreshing)
	}
	ac.hold <- struct{}{}
	res := awaitAccountsResult(t, sc)
	if res.Vendor != client.VendorClaude || sc.accountsView.checking[client.VendorClaude] {
		t.Fatalf("result = %+v, checking = %v, want the vendor's check finished", res, sc.accountsView.checking)
	}
	if calls := ac.checks(); len(calls) != 1 || calls[0] != client.VendorClaude {
		t.Fatalf("host saw checks %q, want only claude (and a double click sends one)", calls)
	}
}

// TestFirstCheckFailureShowsCouldntCheckWithRetry covers a check call that
// fails before any host result exists: the card must still show a chip.
func TestFirstCheckFailureShowsCouldntCheckWithRetry(t *testing.T) {
	t.Parallel()
	ac := &fakeAppAccountsClient{inc: testAccInc, checkErr: context.DeadlineExceeded}
	fresh := client.Account{Vendor: client.VendorClaude, State: client.AccountStateUnknown, QuotaKnown: true, CLI: client.AccountCLIUnknown}
	sc := newAccountsCheckScreens(t, ac, []client.Account{fresh})
	runAccountsFrames(t, sc, 1)
	if !sc.accountsView.refreshing {
		t.Fatal("an unchecked pane must check on open")
	}
	if res := awaitAccountsResult(t, sc); res.Err == nil {
		t.Fatal("the scripted check must fail")
	}
	got, _ := sc.accounts.Account(client.VendorClaude)
	chip := accountLoginChip(&got, shotNow(), sc.accountsView.refreshing, sc.accountsView.listErr != "")
	if chip.Tag.Text != chipCouldntCheck || !chip.Retry {
		t.Fatalf("chip after a failed first check = %+v, want Couldn't check with Retry", chip)
	}
}
