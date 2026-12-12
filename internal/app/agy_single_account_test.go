package app

import (
	"context"
	"log/slog"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/workspace"
)

const (
	extraClaudeAccount = "work-2"
	secondAgyAccount   = "second-google"
)

// capacityProbe records which accounts the scheduler asked about, so a test
// can show that no second agy account was ever considered.
type capacityProbe struct {
	mu    sync.Mutex
	asked []string
}

func (*capacityProbe) HasCapacity(context.Context) (bool, error) { return true, nil }

func (p *capacityProbe) HasCapacityFor(_ context.Context, vendorName, accountID string) (bool, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.asked = append(p.asked, vendorName+"/"+accountID)
	return true, nil
}

func (p *capacityProbe) askedAccounts() []string {
	p.mu.Lock()
	defer p.mu.Unlock()
	return slices.Clone(p.asked)
}

func TestAgyKeepsOneAccountWhileClaudeKeepsExtraAccounts(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	logs := &testutil.SyncBuffer{}
	oldLogger := slog.Default()
	slog.SetDefault(slog.New(slog.NewJSONHandler(logs, nil)))
	t.Cleanup(func() { slog.SetDefault(oldLogger) })

	clk := clock.NewFake(time.Unix(1_700_000_000, 0))
	accounts := vendor.NewAccounts(clk, []vendor.AccountVendor{{Name: VendorClaude, DirectQuota: true}, {Name: VendorAGY, DirectQuota: true}})
	dataDir := filepath.Join(t.TempDir(), "data")
	if err := os.MkdirAll(dataDir, 0o700); err != nil {
		t.Fatal(err)
	}
	hostCfg := func(context.Context) (workspace.HostConfig, error) {
		return workspace.HostConfig{
			MultiAccountEnabled: true, MultiAccountTermsAccepted: true,
			ExtraAccounts: map[string][]string{VendorClaude: {extraClaudeAccount}, VendorAGY: {secondAgyAccount}},
		}, nil
	}
	if err := syncConfiguredAccounts(ctx, accounts, dataDir, hostCfg); err != nil {
		t.Fatalf("syncConfiguredAccounts: %v", err)
	}

	assertSecondAgyNotRegistered(t, accounts, dataDir)
	assertClaudeKeepsExtraAccount(t, accounts, hostCfg, clk)
	assertAgyIgnoredReason(t, accounts, logs.String())
	assertSchedulerNeverPicksSecondAgy(t, accounts, hostCfg, clk)
}

func assertSecondAgyNotRegistered(t *testing.T, accounts *vendor.Accounts, dataDir string) {
	t.Helper()
	if got := accounts.VendorAccounts(VendorAGY); len(got) != 1 || got[0].ID != vendorDefaultAccount {
		t.Fatalf("agy accounts = %+v, want only the default", got)
	}
	if _, ok := accounts.AccountByID(VendorAGY, secondAgyAccount); ok {
		t.Fatal("the configured second agy account must not be registered")
	}
	if _, ok := accounts.AccountHomeFor(VendorAGY, secondAgyAccount); ok {
		t.Fatal("the configured second agy account must have no home")
	}
	if _, err := os.Lstat(filepath.Join(dataDir, "vendor-homes", VendorAGY)); !os.IsNotExist(err) {
		t.Fatalf("no agy account home may be created, err=%v", err)
	}
}

func assertClaudeKeepsExtraAccount(t *testing.T, accounts *vendor.Accounts, hostCfg HostConfigReader, clk clock.Clock) {
	t.Helper()
	if got := accounts.VendorAccounts(VendorClaude); len(got) != 2 {
		t.Fatalf("claude accounts = %+v, want default and the extra account", got)
	}
	if home, ok := accounts.AccountHomeFor(VendorClaude, extraClaudeAccount); !ok || home.ConfigDir == "" {
		t.Fatalf("claude extra account home = (%+v, %v)", home, ok)
	}
	// Reassignment still moves a Claude task to its second account.
	picker := newAccountPicker(accounts, hostCfg, clk)
	to, allLimited, _, _, err := picker.PickForTask(t.Context(), VendorClaude, "", vendorDefaultAccount)
	if err != nil || allLimited || to != extraClaudeAccount {
		t.Fatalf("claude reassignment = (%q, allLimited=%v, err=%v), want %s", to, allLimited, err, extraClaudeAccount)
	}
}

func assertAgyIgnoredReason(t *testing.T, accounts *vendor.Accounts, logs string) {
	t.Helper()
	snap := accounts.Snapshot()
	for i := range snap {
		acc := &snap[i]
		want := ""
		if acc.Vendor == VendorAGY {
			want = vendor.ExtraAccountsUnsupported
		}
		if acc.ExtraAccountsIgnored != want || accountView(acc).ExtraAccountsIgnored != want {
			t.Fatalf("%s/%s reason = %q, want %q", acc.Vendor, acc.ID, acc.ExtraAccountsIgnored, want)
		}
	}
	// One clear, safe line: the vendor and a reason code, never the configured ID.
	var lines []string
	for line := range strings.SplitSeq(logs, "\n") {
		if strings.Contains(line, "ignored extra vendor accounts") {
			lines = append(lines, line)
		}
	}
	if len(lines) != 1 {
		t.Fatalf("ignored-accounts log lines = %d, want 1:\n%s", len(lines), logs)
	}
	for _, want := range []string{`"vendor":"agy"`, `"reason_code":"single_account_vendor"`} {
		if !strings.Contains(lines[0], want) {
			t.Fatalf("log line %q lacks %s", lines[0], want)
		}
	}
	if strings.Contains(logs, secondAgyAccount) {
		t.Fatalf("the configured account ID leaked into the log:\n%s", logs)
	}
}

func assertSchedulerNeverPicksSecondAgy(t *testing.T, accounts *vendor.Accounts, hostCfg HostConfigReader, clk clock.Clock) {
	t.Helper()
	ctx := t.Context()
	picker := newAccountPicker(accounts, hostCfg, clk)
	probe := &capacityProbe{}

	got, err := picker.CandidateAccounts(ctx, VendorAGY, "", secondAgyAccount, "")
	if err != nil || !slices.Equal(got, []string{vendorDefaultAccount}) {
		t.Fatalf("agy candidates = (%v, %v), want only the default even when the second is preferred", got, err)
	}
	room, err := picker.HasEligibleAccountWithCapacity(ctx, probe, VendorAGY, "")
	if err != nil || !room {
		t.Fatalf("agy capacity = (%v, %v), want room on the default", room, err)
	}
	asked := probe.askedAccounts()
	if len(asked) == 0 || slices.ContainsFunc(asked, func(a string) bool { return a != VendorAGY+"/"+vendorDefaultAccount }) {
		t.Fatalf("scheduler asked about %v, want the default agy account only", asked)
	}
	// Reassignment after a quota failure: nothing else to move to.
	assertNoAgyAccountPicked(t, picker, vendorDefaultAccount)
	// The default is blocked: no second account stands in for it.
	accounts.MarkQuotaCooldown(VendorAGY, vendorDefaultAccount, time.Hour)
	assertNoAgyAccountPicked(t, picker, "")
	if accounts.QuotaAllows(VendorAGY) {
		t.Fatal("a blocked default agy account must block agy")
	}
}

func assertNoAgyAccountPicked(t *testing.T, picker *accountPicker, exclude string) {
	t.Helper()
	to, allLimited, _, _, err := picker.PickForTask(t.Context(), VendorAGY, "", exclude)
	if err != nil || to != "" || !allLimited {
		t.Fatalf("agy pick (exclude %q) = (%q, allLimited=%v, err=%v), want no account", exclude, to, allLimited, err)
	}
}
