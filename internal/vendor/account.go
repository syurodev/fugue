package vendor

import (
	"math"
	"slices"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// AccountState is the state of a vendor account (orchestration §8).
type AccountState string

// Account states.
const (
	AccountOK         AccountState = "ok"
	AccountPaused     AccountState = "paused"
	AccountNeedsLogin AccountState = "needs_login"
	// AccountUnknown is an account whose login nothing has stated yet: never
	// reported as ok, because ok claims the account can run a turn.
	AccountUnknown AccountState = "unknown"
)

// CLIState is whether the vendor's CLI was found on the host the last time a
// check ran.
type CLIState string

// CLI states. CLIUnknown holds until the first check finishes.
const (
	CLIUnknown   CLIState = "unknown"
	CLIInstalled CLIState = "installed"
	CLIMissing   CLIState = "not_installed"
)

// CheckOutcome is how the latest login check of an account ended. It is empty
// before the first check.
type CheckOutcome string

// Check outcomes.
const (
	CheckOutcomeOK           CheckOutcome = "ok"
	CheckOutcomeNotInstalled CheckOutcome = "not_installed"
	CheckOutcomeFailed       CheckOutcome = "failed"
	CheckOutcomeTimedOut     CheckOutcome = "timed_out"
)

// FailureClass is how an adapter classifies a failed turn for the account
// (orchestration §8, vendor-runtime §11). Only Auth and Quota change account
// state; a temporary 429 is the vendor's own retry and Fugue stays out of it.
type FailureClass string

// Failure classes. The empty class is any other failure.
const (
	FailureNone        FailureClass = ""
	FailureAuth        FailureClass = "auth"
	FailureQuota       FailureClass = "quota"
	FailureRateLimited FailureClass = "rate_limited"
)

// Bounds on vendor-reported quota data, which is untrusted input.
const (
	maxQuotaWindows     = 8
	maxWindowNameLen    = 32
	maxResetHorizon     = 400 * 24 * time.Hour
	QuotaGateThreshold  = 0.85
	quotaStatusRejected = "rejected"
)

// Account is one vendor account as the host reports it. Windows is empty and
// QuotaKnown false for a vendor with no quota signal: the scheduler treats
// that as "unknown", never as "unlimited".
type Account struct {
	Vendor      string
	ID          string
	State       AccountState
	PausedUntil time.Time
	Login       LoginState
	QuotaKnown  bool
	Windows     []Window
	UpdatedAt   time.Time
	// CLI says whether the vendor CLI was found. CheckedAt is when a check
	// last learned the login or the missing CLI; zero before any check.
	// CheckFailed is true when the latest check could not tell, and the other
	// fields then hold the last known state.
	CLI         CLIState
	CheckedAt   time.Time
	CheckFailed bool
	// CheckOutcome is how the latest check ended, so a client can say why a
	// failed check failed.
	CheckOutcome CheckOutcome
	// ExtraAccountsIgnored is ExtraAccountsUnsupported when extra accounts
	// were configured for a vendor that allows one account only; empty
	// otherwise.
	ExtraAccountsIgnored string
}

// AccountVendor declares one vendor the registry tracks.
type AccountVendor struct {
	Name        string
	DirectQuota bool
}

type accountKey struct {
	vendor string
	id     string
}

type accountRecord struct {
	vendor        AccountVendor
	id            string
	home          AccountHome
	login         LoginState
	needsLogin    bool
	cooldownUntil time.Time
	windows       map[string]Window
	updatedAt     time.Time
	cli           CLIState
	checkedAt     time.Time
	checkFailed   bool
	checkOutcome  CheckOutcome
	extraIgnored  string
}

// Accounts holds vendor accounts in memory (F9.10a default account; F11.8
// opt-in extra accounts per vendor). State is derived from what was observed:
// a login status from the CLI's own status command, a failed(auth) turn, and
// the vendor's quota windows. Nothing here reads a vendor credential (VR-03).
type Accounts struct {
	clk          clock.Clock
	mu           sync.Mutex
	multiEnabled bool
	vendors      map[string]AccountVendor
	records      map[accountKey]*accountRecord
	order        []accountKey
	onChange     func(*Account)
}

// NewAccounts builds a registry with one default account per named vendor.
func NewAccounts(clk clock.Clock, vendors []AccountVendor) *Accounts {
	a := &Accounts{
		clk:     clk,
		vendors: make(map[string]AccountVendor, len(vendors)),
		records: make(map[accountKey]*accountRecord, len(vendors)),
	}
	for _, v := range vendors {
		a.vendors[v.Name] = v
		key := accountKey{vendor: v.Name, id: DefaultAccountID}
		a.records[key] = &accountRecord{vendor: v, id: DefaultAccountID, login: LoginUnknown, cli: CLIUnknown, windows: map[string]Window{}}
		a.order = append(a.order, key)
	}
	return a
}

// SetMultiAccountEnabled enables or disables opt-in extra accounts per vendor.
// When disabled, selection and quota checks fail closed to the default account.
func (a *Accounts) SetMultiAccountEnabled(enabled bool) {
	a.mu.Lock()
	a.multiEnabled = enabled
	a.mu.Unlock()
}

// MultiAccountEnabled reports whether opt-in extra accounts are enabled.
func (a *Accounts) MultiAccountEnabled() bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.multiEnabled
}

// RegisterAccount adds an extra account for vendor with its prepared home.
func (a *Accounts) RegisterAccount(vendorName, accountID string, home AccountHome) error {
	if err := ValidateAccountID(accountID); err != nil {
		return err
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	v, ok := a.vendors[vendorName]
	if !ok {
		return errcode.New(errcode.InvalidArgument, "unknown vendor for account registration")
	}
	if !SupportsExtraAccounts(vendorName) {
		return errcode.New(errcode.FailedPrecondition, "vendor supports a single account only")
	}
	key := accountKey{vendor: vendorName, id: accountID}
	if _, exists := a.records[key]; exists {
		return errcode.New(errcode.AlreadyExists, "account already registered")
	}
	a.records[key] = &accountRecord{
		vendor: v, id: accountID, home: home, login: LoginUnknown, cli: CLIUnknown, windows: map[string]Window{},
	}
	a.order = append(a.order, key)
	return nil
}

// RemoveAccount removes a registered extra account (never the default account).
func (a *Accounts) RemoveAccount(vendorName, accountID string) error {
	if accountID == "" || accountID == DefaultAccountID {
		return errcode.New(errcode.InvalidArgument, "cannot remove the default vendor account")
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	key := accountKey{vendor: vendorName, id: accountID}
	if _, exists := a.records[key]; !exists {
		return errcode.New(errcode.NotFound, "vendor account not found")
	}
	delete(a.records, key)
	a.order = slices.DeleteFunc(a.order, func(k accountKey) bool { return k == key })
	return nil
}

// SetOnChange registers the callback that receives an account after an
// observation changed what Snapshot reports for it. It runs on the observing
// goroutine without the registry lock, so concurrent callbacks may interleave:
// a receiver that publishes must re-read the account with Account.
func (a *Accounts) SetOnChange(fn func(*Account)) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.onChange = fn
}

// ObserveLogin records the login status on vendor's default account.
func (a *Accounts) ObserveLogin(vendor string, login LoginState) {
	a.ObserveAccountLogin(vendor, DefaultAccountID, login)
}

// ObserveAccountLogin records the login status a completed check of the CLI
// reported for one account. The CLI was found, so a logged-out status needs
// login and a logged-in one clears it. An unknown status keeps the last known
// login and marks the check failed: the CLI did not say, and "signed in" must
// never be guessed.
func (a *Accounts) ObserveAccountLogin(vendor, accountID string, login LoginState) {
	now := a.clk.Now()
	a.observe(vendor, accountID, func(r *accountRecord) {
		r.cli = CLIInstalled
		switch login {
		case LoginMissing:
			r.login, r.needsLogin = login, true
		case LoginActive:
			r.login, r.needsLogin = login, false
		case LoginUnknown:
			r.checkFailed, r.checkOutcome = true, CheckOutcomeFailed
			return
		}
		r.checkedAt, r.checkFailed, r.checkOutcome = now, false, CheckOutcomeOK
	})
}

// NoteExtraAccountsIgnored records that extra accounts configured for vendor
// were ignored because the vendor allows one account only, so a client can say
// why. It touches the default account only.
func (a *Accounts) NoteExtraAccountsIgnored(vendor string) {
	a.observe(vendor, DefaultAccountID, func(r *accountRecord) { r.extraIgnored = ExtraAccountsUnsupported })
}

// ObserveCLIMissing records that a check did not find the vendor's CLI. The
// login is unknown again: nothing can state it without the CLI.
func (a *Accounts) ObserveCLIMissing(vendor string) {
	now := a.clk.Now()
	a.observe(vendor, DefaultAccountID, func(r *accountRecord) {
		r.cli, r.login, r.needsLogin = CLIMissing, LoginUnknown, false
		r.checkedAt, r.checkFailed, r.checkOutcome = now, false, CheckOutcomeNotInstalled
	})
}

// ObserveCheckFailed records that a check could not finish: outcome is
// CheckOutcomeTimedOut for a check that ran out of time, else
// CheckOutcomeFailed. The last known state and its time stay.
func (a *Accounts) ObserveCheckFailed(vendor string, outcome CheckOutcome) {
	a.observe(vendor, DefaultAccountID, func(r *accountRecord) { r.checkFailed, r.checkOutcome = true, outcome })
}

// ObserveQuota merges quota windows into vendor's default account.
func (a *Accounts) ObserveQuota(vendor string, limit *RateLimit) {
	a.ObserveAccountQuota(vendor, DefaultAccountID, limit)
}

// ObserveAccountQuota merges the windows of one quota observation into the account.
// Windows are validated first: a window with a bad name or a non-finite or
// negative utilization is dropped, utilization is clamped to [0, 1], and a
// reset time that is zero, in the past or past the horizon is kept as unknown.
func (a *Accounts) ObserveAccountQuota(vendor, accountID string, limit *RateLimit) {
	if limit == nil {
		return
	}
	now := a.clk.Now()
	a.observe(vendor, accountID, func(r *accountRecord) {
		if limit.Complete {
			clear(r.windows)
		}
		for i := range min(len(limit.Windows), maxQuotaWindows) {
			w, ok := sanitizeWindow(&limit.Windows[i], now)
			if !ok {
				continue
			}
			// Names are untrusted: a known window always updates, a new one
			// past the cap is dropped, and nothing known is evicted.
			if _, known := r.windows[w.Name]; known || len(r.windows) < maxQuotaWindows {
				r.windows[w.Name] = w
			}
		}
	})
}

// ObserveFailure applies a classified failed turn to vendor's default account.
func (a *Accounts) ObserveFailure(vendor string, class FailureClass) {
	a.ObserveAccountFailure(vendor, DefaultAccountID, class)
}

// ObserveAccountFailure applies a classified failed turn to one account.
// failed(auth) needs login; failed(quota) changes nothing by itself.
func (a *Accounts) ObserveAccountFailure(vendor, accountID string, class FailureClass) {
	if class != FailureAuth {
		return
	}
	a.observe(vendor, accountID, func(r *accountRecord) { r.needsLogin = true })
}

// MarkQuotaCooldown pauses an account for d on the injected clock when no
// later window reset is already set, preventing immediate re-selection loops.
func (a *Accounts) MarkQuotaCooldown(vendor, accountID string, d time.Duration) {
	if d <= 0 {
		return
	}
	until := a.clk.Now().Add(d)
	a.observe(vendor, accountID, func(r *accountRecord) {
		if until.After(r.cooldownUntil) {
			r.cooldownUntil = until
		}
	})
}

// Snapshot returns every active account in registration order (only default
// accounts when multi-account opt-in is disabled). A pause past its reset reads as ok.
func (a *Accounts) Snapshot() []Account {
	now := a.clk.Now()
	a.mu.Lock()
	defer a.mu.Unlock()
	out := make([]Account, 0, len(a.order))
	for _, key := range a.order {
		if !a.multiEnabled && key.id != DefaultAccountID {
			continue
		}
		out = append(out, a.records[key].view(now))
	}
	return out
}

// VendorAccounts returns all active accounts for vendor in registration order.
func (a *Accounts) VendorAccounts(vendor string) []Account {
	now := a.clk.Now()
	a.mu.Lock()
	defer a.mu.Unlock()
	var out []Account
	for _, key := range a.order {
		if key.vendor != vendor {
			continue
		}
		if !a.multiEnabled && key.id != DefaultAccountID {
			continue
		}
		out = append(out, a.records[key].view(now))
	}
	return out
}

// Account returns one vendor's default account, or false for an unknown vendor.
func (a *Accounts) Account(vendor string) (Account, bool) {
	return a.AccountByID(vendor, DefaultAccountID)
}

// AccountByID returns one specific account of vendor, or false if not found.
func (a *Accounts) AccountByID(vendor, accountID string) (Account, bool) {
	if accountID == "" {
		accountID = DefaultAccountID
	}
	now := a.clk.Now()
	a.mu.Lock()
	defer a.mu.Unlock()
	if !a.multiEnabled && accountID != DefaultAccountID {
		return Account{}, false
	}
	r, ok := a.records[accountKey{vendor: vendor, id: accountID}]
	if !ok {
		return Account{}, false
	}
	return r.view(now), true
}

// AccountHomeFor returns the AccountHome for (vendor, accountID).
// Fails closed to false for non-default accounts when multi-account is disabled.
func (a *Accounts) AccountHomeFor(vendor, accountID string) (AccountHome, bool) {
	if accountID == "" {
		accountID = DefaultAccountID
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	if !a.multiEnabled && accountID != DefaultAccountID {
		return AccountHome{}, false
	}
	r, ok := a.records[accountKey{vendor: vendor, id: accountID}]
	if !ok {
		return AccountHome{}, false
	}
	return r.home, true
}

// QuotaAllows reports whether at least one active account for vendor may accept
// new team tasks under the §8 (OR-09) 85% quota gate and account health rules.
func (a *Accounts) QuotaAllows(vendor string) bool {
	accounts := a.VendorAccounts(vendor)
	if len(accounts) == 0 {
		return true
	}
	now := a.clk.Now()
	for i := range accounts {
		if accountQuotaAllows(&accounts[i], now) {
			return true
		}
	}
	return false
}

// QuotaAllowsAccount reports whether a specific account of vendor passes the
// §8 (OR-09) 85% quota gate and account health rules.
func (a *Accounts) QuotaAllowsAccount(vendor, accountID string) bool {
	acc, ok := a.AccountByID(vendor, accountID)
	if !ok {
		return false
	}
	return accountQuotaAllows(&acc, a.clk.Now())
}

func accountQuotaAllows(acc *Account, now time.Time) bool {
	if acc.State == AccountPaused || acc.State == AccountNeedsLogin {
		return false
	}
	for _, w := range acc.Windows {
		if (w.Utilization >= QuotaGateThreshold || w.Status == quotaStatusRejected) &&
			(w.ResetsAt.IsZero() || w.ResetsAt.After(now)) {
			return false
		}
	}
	return true
}

// NextQuotaReset returns the earliest future reset timestamp across paused or
// gate-blocked accounts, or zero when no bounded reset is known (OR-09).
func NextQuotaReset(accounts []Account, now time.Time) time.Time {
	var earliest time.Time
	for i := range accounts {
		candidate := nextAccountQuotaReset(&accounts[i], now)
		if !candidate.IsZero() && (earliest.IsZero() || candidate.Before(earliest)) {
			earliest = candidate
		}
	}
	return earliest
}

func nextAccountQuotaReset(acc *Account, now time.Time) time.Time {
	if acc.State == AccountNeedsLogin {
		return time.Time{}
	}
	var earliest time.Time
	consider := func(t time.Time) {
		if t.After(now) && (earliest.IsZero() || t.Before(earliest)) {
			earliest = t
		}
	}
	if acc.State == AccountPaused {
		consider(acc.PausedUntil)
	}
	for _, w := range acc.Windows {
		if (w.Utilization >= QuotaGateThreshold || w.Status == quotaStatusRejected) && w.ResetsAt.After(now) {
			consider(w.ResetsAt)
		}
	}
	return earliest
}

func (a *Accounts) observe(vendor, accountID string, apply func(*accountRecord)) {
	if accountID == "" {
		accountID = DefaultAccountID
	}
	now := a.clk.Now()
	a.mu.Lock()
	r, ok := a.records[accountKey{vendor: vendor, id: accountID}]
	if !ok {
		a.mu.Unlock()
		return
	}
	before := r.view(now)
	apply(r)
	r.updatedAt = now
	after := r.view(now)
	notify := a.onChange
	a.mu.Unlock()
	if notify != nil && !sameAccount(&before, &after) {
		notify(&after)
	}
}

func (r *accountRecord) view(now time.Time) Account {
	out := Account{
		Vendor: r.vendor.Name, ID: r.id, State: AccountOK, Login: r.login,
		QuotaKnown: r.vendor.DirectQuota, UpdatedAt: r.updatedAt,
		CLI: r.cli, CheckedAt: r.checkedAt, CheckFailed: r.checkFailed, CheckOutcome: r.checkOutcome,
		ExtraAccountsIgnored: r.extraIgnored,
		Windows:              make([]Window, 0, len(r.windows)),
	}
	for _, w := range r.windows {
		out.Windows = append(out.Windows, w)
		if exhausted(&w) && w.ResetsAt.After(now) && w.ResetsAt.After(out.PausedUntil) {
			out.PausedUntil = w.ResetsAt
		}
	}
	if r.cooldownUntil.After(now) && r.cooldownUntil.After(out.PausedUntil) {
		out.PausedUntil = r.cooldownUntil
	}
	slices.SortFunc(out.Windows, func(x, y Window) int {
		switch {
		case x.Name < y.Name:
			return -1
		case x.Name > y.Name:
			return 1
		}
		return 0
	})
	switch {
	case r.needsLogin:
		out.State, out.PausedUntil = AccountNeedsLogin, time.Time{}
	case !out.PausedUntil.IsZero():
		out.State = AccountPaused
	case r.login == LoginUnknown:
		out.State = AccountUnknown
	}
	return out
}

func exhausted(w *Window) bool {
	return w.Status == "rejected" || w.Utilization >= 1
}

func sameAccount(x, y *Account) bool {
	return x.State == y.State && x.Login == y.Login && x.PausedUntil.Equal(y.PausedUntil) &&
		x.CLI == y.CLI && x.CheckedAt.Equal(y.CheckedAt) && x.CheckFailed == y.CheckFailed && x.CheckOutcome == y.CheckOutcome &&
		x.ExtraAccountsIgnored == y.ExtraAccountsIgnored &&
		sameWindows(x.Windows, y.Windows)
}

func sameWindows(x, y []Window) bool {
	return slices.EqualFunc(x, y, func(p, q Window) bool {
		return p.Name == q.Name && p.Utilization == q.Utilization && p.ResetsAt.Equal(q.ResetsAt) && p.Status == q.Status &&
			p.Group == q.Group && p.Label == q.Label
	})
}

func sanitizeWindow(w *Window, now time.Time) (Window, bool) {
	if !validWindowName(w.Name) || math.IsNaN(w.Utilization) || math.IsInf(w.Utilization, 0) || w.Utilization < 0 {
		return Window{}, false
	}
	out := Window{
		Name: w.Name, Utilization: min(w.Utilization, 1),
		Group: SanitizeQuotaText(w.Group, MaxQuotaGroupRunes), Label: SanitizeQuotaText(w.Label, MaxQuotaLabelRunes),
	}
	if w.ResetsAt.After(now) && w.ResetsAt.Before(now.Add(maxResetHorizon)) {
		out.ResetsAt = w.ResetsAt.UTC()
	}
	switch w.Status {
	case "allowed", "allowed_warning", "rejected":
		out.Status = w.Status
	}
	return out, true
}

func validWindowName(name string) bool {
	if name == "" || len(name) > maxWindowNameLen {
		return false
	}
	for _, c := range name {
		if (c < 'a' || c > 'z') && (c < '0' || c > '9') && c != '_' {
			return false
		}
	}
	return true
}
