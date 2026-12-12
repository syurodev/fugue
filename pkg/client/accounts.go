package client

import (
	"context"
	"fmt"

	"connectrpc.com/connect"

	accountsv1 "github.com/syurodev/fugue/pkg/pb/fugue/accounts/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/accounts/v1/accountsv1connect"
)

// TopicQuota, TopicLogin, and their event names mirror the host's accounts
// topic contracts (host-api §5.1, F9.10a, F9.10b).
const (
	TopicQuota               = "quota"
	EventQuotaAccountChanged = "quota.account_changed"
	TopicLogin               = "login"
	EventLoginProgress       = "login.progress"
)

// Account states, probe login states, quota window statuses, and login progress
// states reported by the host accounts service.
const (
	AccountStateOK         = "ok"
	AccountStatePaused     = "paused"
	AccountStateNeedsLogin = "needs_login"
	AccountStateUnknown    = "unknown"

	AccountCLIUnknown      = "unknown"
	AccountCLIInstalled    = "installed"
	AccountCLINotInstalled = "not_installed"

	CheckOutcomeOK           = "ok"
	CheckOutcomeNotInstalled = "not_installed"
	CheckOutcomeFailed       = "failed"
	CheckOutcomeTimedOut     = "timed_out"

	AccountLoginUnknown   = "unknown"
	AccountLoginLoggedIn  = "logged_in"
	AccountLoginLoggedOut = "logged_out"

	QuotaStatusAllowed        = "allowed"
	QuotaStatusAllowedWarning = "allowed_warning"
	QuotaStatusRejected       = "rejected"

	LoginStateStarted       = "started"
	LoginStateWaiting       = "waiting"
	LoginStateSucceeded     = "succeeded"
	LoginStateFailed        = "failed"
	LoginStateCancelled     = "cancelled"
	LoginStateTimedOut      = "timed_out"
	LoginStateNeedsTerminal = "needs_terminal"
)

// QuotaWindow is one rate-limit or usage window reported by a vendor.
type QuotaWindow struct {
	Name        string  `json:"name"`
	Utilization float64 `json:"utilization"`
	ResetsAt    string  `json:"resets_at,omitempty"`
	Status      string  `json:"status,omitempty"`
	// Group and Label are the vendor's display text for a vendor that groups
	// its windows (agy); empty otherwise.
	Group string `json:"group,omitempty"`
	Label string `json:"label,omitempty"`
}

// Account is the Host API view of one vendor's default account.
type Account struct {
	Vendor      string        `json:"vendor"`
	State       string        `json:"state"`
	PausedUntil string        `json:"paused_until,omitempty"`
	Login       string        `json:"login"`
	QuotaKnown  bool          `json:"quota_known"`
	QuotaGate   float64       `json:"quota_gate,omitempty"`
	Windows     []QuotaWindow `json:"windows"`
	UpdatedAt   string        `json:"updated_at,omitempty"`
	// CLI is "unknown", "installed" or "not_installed". CheckedAt is when a
	// check last learned the login or the missing CLI (RFC 3339, empty before
	// any check). CheckFailed means the latest check could not tell, so Login
	// and CheckedAt hold the last known state.
	CLI         string `json:"cli"`
	CheckedAt   string `json:"checked_at,omitempty"`
	CheckFailed bool   `json:"check_failed,omitempty"`
	// CheckOutcome is how the latest check ended (a CheckOutcome constant);
	// empty before any check.
	CheckOutcome string `json:"check_outcome,omitempty"`
	// ExtraAccountsIgnored is "single_account_vendor" when extra accounts
	// configured for this vendor were ignored because it allows one account
	// only; empty otherwise.
	ExtraAccountsIgnored string `json:"extra_accounts_ignored,omitempty"`
}

// AccountCheck is what one vendor's check found: Outcome is one of the
// CheckOutcome constants.
type AccountCheck struct {
	Vendor  string
	Outcome string
}

// AccountChecks is the reply to CheckAccounts: a result per checked vendor and
// the accounts after the checks.
type AccountChecks struct {
	Checks   []AccountCheck
	Accounts []Account
}

// LoginProgress is the `login` topic view of one CLI login attempt. Prompt is
// relayed verbatim from the CLI as untrusted text.
type LoginProgress struct {
	Vendor  string `json:"vendor"`
	LoginID string `json:"login_id"`
	State   string `json:"state"`
	Prompt  string `json:"prompt,omitempty"`
}

// StartLoginResult is the reply to StartLogin.
type StartLoginResult struct {
	LoginID string
}

type quotaSnapshotPayload struct {
	Accounts []Account `json:"accounts"`
}

type loginSnapshotPayload struct {
	Logins []LoginProgress `json:"logins"`
}

// ListAccounts returns the accounts as the host last observed them. It never
// runs a vendor CLI; CheckAccounts does.
func (c *Client) ListAccounts(ctx context.Context) ([]Account, error) {
	res, err := accountsv1connect.NewAccountServiceClient(c.hc, c.base).ListAccounts(ctx,
		connect.NewRequest(&accountsv1.ListAccountsRequest{}))
	if err != nil {
		return nil, fmt.Errorf("list accounts: %w", err)
	}
	accs := res.Msg.GetAccounts()
	out := make([]Account, 0, len(accs))
	for _, a := range accs {
		out = append(out, accountFromProto(a))
	}
	return out, nil
}

// CheckAccounts asks the host to run the named vendors' CLI checks in parallel
// (every vendor when none is named) and returns a result per vendor plus the
// accounts. One vendor's failure does not fail the call.
func (c *Client) CheckAccounts(ctx context.Context, vendors ...string) (AccountChecks, error) {
	req := &accountsv1.CheckAccountsRequest{}
	for _, v := range vendors {
		req.Vendors = append(req.Vendors, vendorProto(v))
	}
	res, err := accountsv1connect.NewAccountServiceClient(c.hc, c.base).CheckAccounts(ctx, connect.NewRequest(req))
	if err != nil {
		return AccountChecks{}, fmt.Errorf("check accounts: %w", err)
	}
	out := AccountChecks{
		Checks:   make([]AccountCheck, 0, len(res.Msg.GetChecks())),
		Accounts: make([]Account, 0, len(res.Msg.GetAccounts())),
	}
	for _, ck := range res.Msg.GetChecks() {
		out.Checks = append(out.Checks, AccountCheck{Vendor: vendorString(ck.GetVendor()), Outcome: ck.GetOutcome()})
	}
	for _, a := range res.Msg.GetAccounts() {
		out.Accounts = append(out.Accounts, accountFromProto(a))
	}
	return out, nil
}

// StartLogin starts the named vendor CLI's own login command on the host.
// Progress streams on TopicLogin; the host never opens a browser or touches
// vendor credentials.
func (c *Client) StartLogin(ctx context.Context, vendor string) (StartLoginResult, error) {
	res, err := accountsv1connect.NewAccountServiceClient(c.hc, c.base).StartLogin(ctx,
		connect.NewRequest(&accountsv1.StartLoginRequest{Vendor: vendorProto(vendor)}))
	if err != nil {
		return StartLoginResult{}, fmt.Errorf("start login: %w", err)
	}
	return StartLoginResult{LoginID: res.Msg.GetLoginId()}, nil
}

// CancelLogin stops the running login process for vendor on the host.
func (c *Client) CancelLogin(ctx context.Context, vendor string) error {
	_, err := accountsv1connect.NewAccountServiceClient(c.hc, c.base).CancelLogin(ctx,
		connect.NewRequest(&accountsv1.CancelLoginRequest{Vendor: vendorProto(vendor)}))
	if err != nil {
		return fmt.Errorf("cancel login: %w", err)
	}
	return nil
}

// SubmitLoginCode relays one pasted browser code to a running login process on the host.
func (c *Client) SubmitLoginCode(ctx context.Context, commandID, loginID, code string) error {
	_, err := accountsv1connect.NewAccountServiceClient(c.hc, c.base).SubmitLoginCode(ctx,
		connect.NewRequest(&accountsv1.SubmitLoginCodeRequest{
			CommandId: commandID,
			LoginId:   loginID,
			Code:      code,
		}))
	if err != nil {
		return fmt.Errorf("submit login code: %w", err)
	}
	return nil
}

// AccountsCodeOf returns the public error code carried by a failed accounts RPC.
func AccountsCodeOf(err error) (string, bool) {
	detail, ok := errorDetailOf(err)
	if !ok {
		return "", false
	}
	return detail.GetCode(), true
}

// DecodeQuotaSnapshot decodes the `quota` topic snapshot payload.
func DecodeQuotaSnapshot(payload []byte) ([]Account, error) {
	snap, err := decodeJSON[quotaSnapshotPayload](payload, "quota snapshot")
	if err != nil {
		return nil, err
	}
	return snap.Accounts, nil
}

// DecodeQuotaAccountChanged decodes a `quota.account_changed` event payload.
func DecodeQuotaAccountChanged(payload []byte) (Account, error) {
	return decodeJSON[Account](payload, "quota account changed event")
}

// DecodeLoginSnapshot decodes the `login` topic snapshot payload.
func DecodeLoginSnapshot(payload []byte) ([]LoginProgress, error) {
	snap, err := decodeJSON[loginSnapshotPayload](payload, "login snapshot")
	if err != nil {
		return nil, err
	}
	return snap.Logins, nil
}

// DecodeLoginProgress decodes a `login.progress` event payload.
func DecodeLoginProgress(payload []byte) (LoginProgress, error) {
	return decodeJSON[LoginProgress](payload, "login progress event")
}

func accountFromProto(a *accountsv1.Account) Account {
	if a == nil {
		return Account{}
	}
	ws := a.GetWindows()
	windows := make([]QuotaWindow, 0, len(ws))
	for _, w := range ws {
		windows = append(windows, QuotaWindow{
			Name:        w.GetName(),
			Utilization: w.GetUtilization(),
			ResetsAt:    w.GetResetsAt(),
			Status:      w.GetStatus(),
			Group:       w.GetGroup(),
			Label:       w.GetLabel(),
		})
	}
	return Account{
		Vendor:               vendorString(a.GetVendor()),
		State:                a.GetState(),
		PausedUntil:          a.GetPausedUntil(),
		Login:                a.GetLogin(),
		QuotaKnown:           a.GetQuotaKnown(),
		QuotaGate:            a.GetQuotaGate(),
		Windows:              windows,
		UpdatedAt:            a.GetUpdatedAt(),
		CLI:                  a.GetCli(),
		CheckedAt:            a.GetCheckedAt(),
		CheckFailed:          a.GetCheckFailed(),
		CheckOutcome:         a.GetCheckOutcome(),
		ExtraAccountsIgnored: a.GetExtraAccountsIgnored(),
	}
}
