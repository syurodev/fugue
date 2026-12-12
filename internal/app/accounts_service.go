package app

import (
	"context"
	"encoding/json"
	"log/slog"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vendor"
)

// TopicQuota is the account and quota topic (host-api §5.1): an ephemeral
// topic, so a snapshot of the accounts plus a bounded catch-up ring of
// changes. Account state is held in memory in F9.10a, so nothing durable
// backs it. Payloads carry state and quota windows only, never an identity.
const TopicQuota = "quota"

// EventQuotaAccountChanged is the only quota event: the full latest view of
// one account, keyed by vendor so a slow subscriber may coalesce it.
const EventQuotaAccountChanged = "quota.account_changed"

// TopicLogin is the login progress topic (F9.10b): ephemeral, a snapshot of
// the running logins plus a bounded catch-up ring. A payload relays the URL
// and code the vendor CLI printed verbatim — untrusted data that never
// reaches logs, errors or audit metadata.
const TopicLogin = "login"

// EventLoginProgress is the only login event: the full latest view of one
// login attempt, keyed by vendor. A final outcome (succeeded, failed,
// cancelled, timed_out, needs_terminal) is published as a control event that
// the hub never drops.
const EventLoginProgress = "login.progress"

const (
	quotaTopicBuffer = 64
	// LoginTimeout bounds one login attempt (Q-112): fifteen minutes, the
	// codex device-code expiry, past which the code can no longer complete.
	LoginTimeout = 15 * time.Minute
	// LoginCancelLimit bounds one CancelLogin stop of the login process.
	LoginCancelLimit = 12 * time.Second
	// LoginPromptLimit bounds the verbatim relay of what the CLI printed: the
	// prompt lines arrive in the first moments of a login, so anything past
	// the cap is flood, not prompt.
	LoginPromptLimit = 4 << 10
	// QuotaGateThreshold is the host's team quota gate fraction.
	QuotaGateThreshold = vendor.QuotaGateThreshold
)

// QuotaWindowView is one quota window as the Host API shows it.
type QuotaWindowView struct {
	Name        string  `json:"name"`
	Utilization float64 `json:"utilization"`
	ResetsAt    string  `json:"resets_at,omitempty"`
	Status      string  `json:"status,omitempty"`
	// Group and Label are the vendor's sanitized display text for a vendor
	// that groups its windows (agy); empty otherwise.
	Group string `json:"group,omitempty"`
	Label string `json:"label,omitempty"`
}

// AccountView is the safe shape of one account.
type AccountView struct {
	Vendor      string            `json:"vendor"`
	State       string            `json:"state"`
	PausedUntil string            `json:"paused_until,omitempty"`
	Login       string            `json:"login"`
	QuotaKnown  bool              `json:"quota_known"`
	QuotaGate   float64           `json:"quota_gate,omitempty"`
	Windows     []QuotaWindowView `json:"windows"`
	UpdatedAt   string            `json:"updated_at,omitempty"`
	// CLI, CheckedAt and CheckFailed say what the last login check found.
	CLI         string `json:"cli"`
	CheckedAt   string `json:"checked_at,omitempty"`
	CheckFailed bool   `json:"check_failed,omitempty"`
	// CheckOutcome is how the latest check ended: ok, not_installed, failed or
	// timed_out; empty before any check.
	CheckOutcome string `json:"check_outcome,omitempty"`
	// ExtraAccountsIgnored is a reason code, set when extra accounts configured
	// for this vendor were ignored because it allows one account only.
	ExtraAccountsIgnored string `json:"extra_accounts_ignored,omitempty"`
}

type quotaSnapshot struct {
	Accounts []AccountView `json:"accounts"`
}

// AccountsService is the Host API boundary of vendor accounts (F9.10a) and
// of the vendor CLIs' own login commands (F9.10b).
type AccountsService struct {
	accounts *vendor.Accounts
	vendors  *VendorService
	hub      *EventHub
	clk      clock.Clock
	ids      ids.Generator
	logger   *slog.Logger
	goTask   func(name string, fn func(context.Context) error) *supervise.Task

	// notifyMu orders publication: the view is re-read under it, so the last
	// event of a vendor is never older than the registry. It is never held
	// while the registry lock is, and the registry never calls into it.
	notifyMu      sync.Mutex
	blockedMu     sync.Mutex
	lastBlocked   map[string]bool
	reopenMu      sync.Mutex
	reopenRunning bool
	reopenWake    chan struct{}
	onQuotaReopen func()

	// loginsMu guards the running login attempts, at most one per vendor.
	loginsMu sync.Mutex
	logins   map[string]*loginRun

	loginCmdMu    sync.Mutex
	loginDedup    *dedupCache[loginCodeResult]
	loginInflight map[string]*inflightCommand[loginCodeResult]
}

// accountsServiceDeps are the injected seams of the login half. A nil Clock
// and IDs fall back to the production defaults; a nil GoTask disables the
// login half (the host always supplies its supervised task spawner).
type accountsServiceDeps struct {
	Clock  clock.Clock
	IDs    ids.Generator
	Logger *slog.Logger
	// GoTask spawns a supervised goroutine on the host's base context; the
	// login monitor outlives the StartLogin RPC that started it.
	GoTask func(name string, fn func(context.Context) error) *supervise.Task
	// OnQuotaReopen runs on the host lifetime when a paused or quota-gated
	// account reaches its resetsAt boundary.
	OnQuotaReopen func()
}

// newAccountsService registers the quota and login topics and publishes every
// account change on the first.
func newAccountsService(accounts *vendor.Accounts, vendors *VendorService, hub *EventHub, deps accountsServiceDeps) (*AccountsService, error) {
	clk := deps.Clock
	if clk == nil {
		clk = clock.Real{}
	}
	idGen := deps.IDs
	if idGen == nil {
		idGen = ids.NewUUIDv7(clk, ids.CryptoRandom{})
	}
	s := &AccountsService{
		accounts: accounts, vendors: vendors, hub: hub,
		clk: clk, ids: idGen, logger: deps.Logger, goTask: deps.GoTask,
		lastBlocked:   make(map[string]bool),
		reopenWake:    make(chan struct{}, 1),
		onQuotaReopen: deps.OnQuotaReopen,
		logins:        make(map[string]*loginRun),
		loginDedup:    newDedupCache[loginCodeResult](clk, defaultDedupCapacity, defaultDedupTTL),
		loginInflight: make(map[string]*inflightCommand[loginCodeResult]),
	}
	snapshot := func(context.Context) ([]byte, error) {
		return json.Marshal(quotaSnapshot{Accounts: accountViews(accounts.Snapshot())})
	}
	if err := hub.RegisterEphemeral(TopicQuota, snapshot, quotaTopicBuffer); err != nil {
		return nil, err
	}
	if err := hub.RegisterEphemeral(TopicLogin, s.loginSnapshot, quotaTopicBuffer); err != nil {
		return nil, err
	}
	s.seedBlockedSnapshot()
	accounts.SetOnChange(s.publish)
	s.ensureReopenLoop()
	return s, nil
}

func (s *AccountsService) seedBlockedSnapshot() {
	s.blockedMu.Lock()
	defer s.blockedMu.Unlock()
	snap := s.accounts.Snapshot()
	for i := range snap {
		acc := &snap[i]
		s.lastBlocked[acc.Vendor] = !s.accounts.QuotaAllows(acc.Vendor)
	}
}

// publish sends the current view of the changed vendor. It ignores the
// callback's copy, which a concurrent observation may already have outdated.
func (s *AccountsService) publish(changed *vendor.Account) {
	s.notifyMu.Lock()
	account, ok := s.accounts.AccountByID(changed.Vendor, changed.ID)
	if !ok {
		s.notifyMu.Unlock()
		return
	}
	s.publishAccountLocked(&account)
	s.notifyMu.Unlock()
	s.ensureReopenLoop()
}

func (s *AccountsService) publishAccountLocked(account *vendor.Account) {
	s.blockedMu.Lock()
	s.lastBlocked[account.Vendor] = !s.accounts.QuotaAllows(account.Vendor)
	s.blockedMu.Unlock()
	view := accountView(account)
	eventKey := view.Vendor
	if account.ID != "" && account.ID != vendor.DefaultAccountID {
		eventKey = view.Vendor + ":" + account.ID
	}
	payload, err := json.Marshal(view)
	if err != nil {
		s.log().Warn("marshal a quota event", "code", errcode.CodeOf(err))
		return
	}
	if _, err := s.hub.Publish(TopicQuota, Event{Type: EventQuotaAccountChanged, Key: eventKey, Payload: payload, LatestForKey: true}); err != nil {
		s.log().Warn("publish a quota event", "code", errcode.CodeOf(err))
		return
	}
	s.log().Info("vendor quota changed",
		"account_id", account.ID,
		"vendor", account.Vendor,
		"state", view.State,
	)
}

func (s *AccountsService) ensureReopenLoop() {
	if s.goTask == nil || s.onQuotaReopen == nil {
		return
	}
	s.reopenMu.Lock()
	nextReset := vendor.NextQuotaReset(s.accounts.Snapshot(), s.clk.Now())
	if nextReset.IsZero() {
		s.reopenMu.Unlock()
		return
	}
	already := s.reopenRunning
	if !already {
		s.reopenRunning = true
	}
	s.reopenMu.Unlock()
	if already {
		s.wakeReopenLoop()
		return
	}
	s.goTask("accounts-quota-reopen", s.quotaReopenLoop)
}

func (s *AccountsService) wakeReopenLoop() {
	if s.reopenWake == nil {
		return
	}
	select {
	case s.reopenWake <- struct{}{}:
	default:
	}
}

func (s *AccountsService) quotaReopenLoop(ctx context.Context) error {
	defer func() {
		s.reopenMu.Lock()
		s.reopenRunning = false
		s.reopenMu.Unlock()
	}()
	for {
		s.reopenMu.Lock()
		now := s.clk.Now()
		nextReset := vendor.NextQuotaReset(s.accounts.Snapshot(), now)
		if nextReset.IsZero() {
			s.reopenRunning = false
			s.reopenMu.Unlock()
			return nil
		}
		s.reopenMu.Unlock()
		timer := s.clk.NewTimer(nextReset.Sub(now))
		var fired bool
		select {
		case <-ctx.Done():
			timer.Stop()
			return nil
		case <-s.reopenWake:
			timer.Stop()
		case <-timer.C():
			timer.Stop()
			fired = true
		}
		if fired {
			s.handleQuotaResetTick()
		}
	}
}

func (s *AccountsService) handleQuotaResetTick() {
	var reopened []vendor.Account
	s.blockedMu.Lock()
	snap := s.accounts.Snapshot()
	for i := range snap {
		acc := &snap[i]
		wasBlocked := s.lastBlocked[acc.Vendor]
		allowed := s.accounts.QuotaAllows(acc.Vendor)
		if wasBlocked && allowed {
			reopened = append(reopened, *acc)
		}
	}
	s.blockedMu.Unlock()
	for i := range reopened {
		s.publish(&reopened[i])
	}
	if s.onQuotaReopen != nil {
		s.onQuotaReopen()
	}
}

// List returns the accounts as last observed. It never runs a vendor CLI:
// Check does, so opening a pane stays instant and shows what is known.
func (s *AccountsService) List(_ context.Context, principal string) ([]AccountView, error) {
	if !IsLocalPrincipal(principal) {
		return nil, errcode.New(errcode.PermissionDenied, "only local principals may use accounts")
	}
	return accountViews(s.accounts.Snapshot()), nil
}

// AccountCheckView is one vendor's check result.
type AccountCheckView struct{ Vendor, Outcome string }

// Check runs the named vendors' CLI probes in parallel (all registered vendors
// when none is named) and returns a result per vendor plus the accounts. An
// unknown vendor is refused before anything runs; after that no vendor's
// failure fails the call.
func (s *AccountsService) Check(ctx context.Context, principal string, vendors []string) ([]AccountCheckView, []AccountView, error) {
	if !IsLocalPrincipal(principal) {
		return nil, nil, errcode.New(errcode.PermissionDenied, "only local principals may use accounts")
	}
	if len(vendors) == 0 {
		snap := s.accounts.Snapshot()
		for i := range snap {
			vendors = append(vendors, snap[i].Vendor)
		}
	}
	for _, name := range vendors {
		if _, ok := s.accounts.Account(name); !ok {
			return nil, nil, errcode.New(errcode.InvalidArgument, "unknown vendor for an account check")
		}
	}
	checks := s.vendors.checkVendors(ctx, vendors)
	out := make([]AccountCheckView, 0, len(checks))
	for i := range checks {
		out = append(out, AccountCheckView{Vendor: checks[i].Vendor, Outcome: checks[i].Outcome})
	}
	return out, accountViews(s.accounts.Snapshot()), nil
}

// snapshotViews returns the current account views without a refresh. The
// team proposal card uses it: the card shows what is known now, and a vendor
// with no known account reads as unknown (F11.2b).
func (s *AccountsService) snapshotViews() []AccountView {
	return accountViews(s.accounts.Snapshot())
}

func accountViews(accounts []vendor.Account) []AccountView {
	out := make([]AccountView, 0, len(accounts))
	for i := range accounts {
		out = append(out, accountView(&accounts[i]))
	}
	return out
}

func accountView(a *vendor.Account) AccountView {
	view := AccountView{
		Vendor: a.Vendor, State: string(a.State), Login: string(a.Login), QuotaKnown: a.QuotaKnown,
		QuotaGate: vendor.QuotaGateThreshold, CLI: string(a.CLI), CheckFailed: a.CheckFailed, CheckOutcome: string(a.CheckOutcome),
		ExtraAccountsIgnored: a.ExtraAccountsIgnored, Windows: make([]QuotaWindowView, 0, len(a.Windows)),
	}
	if a.State == vendor.AccountPaused {
		view.PausedUntil = a.PausedUntil.UTC().Format(time.RFC3339)
	}
	if !a.UpdatedAt.IsZero() {
		view.UpdatedAt = a.UpdatedAt.UTC().Format(time.RFC3339)
	}
	if !a.CheckedAt.IsZero() {
		view.CheckedAt = a.CheckedAt.UTC().Format(time.RFC3339)
	}
	for _, w := range a.Windows {
		wv := QuotaWindowView{Name: w.Name, Utilization: w.Utilization, Status: w.Status, Group: w.Group, Label: w.Label}
		if !w.ResetsAt.IsZero() {
			wv.ResetsAt = w.ResetsAt.UTC().Format(time.RFC3339)
		}
		view.Windows = append(view.Windows, wv)
	}
	return view
}
