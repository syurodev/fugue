package vendor

import (
	"context"
	"errors"
	"log/slog"
	"path/filepath"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/transcript"
)

func TestAccountsManagementAndQuotaHelpers(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 1, 10, 0, 0, 0, time.UTC))
	reg := NewAccounts(clk, []AccountVendor{{Name: vendorClaude, DirectQuota: true}})
	reg.SetMultiAccountEnabled(true)
	if !reg.MultiAccountEnabled() {
		t.Fatal("MultiAccountEnabled = false, want true")
	}

	if err := reg.RegisterAccount(vendorClaude, "work", AccountHome{ConfigDir: t.TempDir()}); err != nil {
		t.Fatalf("RegisterAccount: %v", err)
	}
	if acc, ok := reg.Account(vendorClaude); !ok || acc.Vendor != vendorClaude {
		t.Fatalf("Account(claude) = (%+v, %v)", acc, ok)
	}
	if !reg.QuotaAllowsAccount(vendorClaude, "work") {
		t.Fatal("QuotaAllowsAccount(work) = false, want true")
	}
	reg.MarkQuotaCooldown(vendorClaude, "work", time.Minute)
	if acc, ok := reg.AccountByID(vendorClaude, "work"); !ok || acc.State != AccountPaused {
		t.Fatalf("after cooldown AccountByID = (%+v, %v), want paused", acc, ok)
	}
	if reg.QuotaAllowsAccount(vendorClaude, "work") || reg.QuotaAllowsAccount(vendorClaude, "missing") {
		t.Fatal("expected cooldown/missing account to fail QuotaAllowsAccount")
	}
}

func TestAccountsRemoveHelpers(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 1, 10, 0, 0, 0, time.UTC))
	reg := NewAccounts(clk, []AccountVendor{{Name: vendorClaude, DirectQuota: true}})
	if err := reg.RegisterAccount(vendorClaude, "work", AccountHome{ConfigDir: t.TempDir()}); err != nil {
		t.Fatalf("RegisterAccount: %v", err)
	}
	if err := reg.RemoveAccount(vendorClaude, DefaultAccountID); err == nil {
		t.Fatal("expected error removing default account")
	}
	if err := reg.RemoveAccount(vendorClaude, "work"); err != nil {
		t.Fatalf("RemoveAccount(work): %v", err)
	}
	if err := reg.RemoveAccount(vendorClaude, "work"); err == nil {
		t.Fatal("expected NotFound removing already-removed account")
	}
}

func TestVendorLogAndNoticeHelpers(t *testing.T) {
	t.Parallel()
	ctx := context.Background()
	LogProtocolFrame(ctx, nil, "s1", "out", "init", 12)
	LogUnsupportedEvent(ctx, slog.Default(), "s1", vendorClaude, "weird_event")

	if _, ok := UnsupportedNoticeLabel([]transcript.Item{{Kind: transcript.UserMessage}}); ok {
		t.Fatal("unexpected unsupported notice")
	}
	if _, ok := UnsupportedNoticeLabel([]transcript.Item{{Kind: transcript.Notice, Metadata: transcript.NoticeMetadata{Code: "unsupported_event"}}}); !ok {
		t.Fatal("expected unsupported notice match")
	}

	for _, tc := range []struct {
		raw  string
		want string
	}{
		{`{bad`, "malformed"},
		{`{"method":"ask"}`, "ask"},
		{`{"type":"assistant"}`, "assistant"},
		{`{"id":1}`, "response"},
		{`{}`, "unknown"},
	} {
		if got := JSONFrameType([]byte(tc.raw)); got != tc.want {
			t.Fatalf("JSONFrameType(%s) = %q, want %q", tc.raw, got, tc.want)
		}
	}
}

func TestVendorModeHelpers(t *testing.T) {
	t.Parallel()
	caps := ModeCapability{Modes: []string{"plan", "auto"}}
	if err := ValidateMode(caps, ""); err != nil {
		t.Fatalf("empty mode rejected: %v", err)
	}
	if err := ValidateMode(caps, "auto"); err != nil {
		t.Fatalf("allowed mode rejected: %v", err)
	}
	if err := ValidateMode(caps, "bad"); !errors.Is(err, ErrInvalidMode) {
		t.Fatalf("ValidateMode(bad) = %v, want ErrInvalidMode", err)
	}
}

func TestVendorListingHelpers(t *testing.T) {
	t.Parallel()
	if ListingTimeoutOr(0) != DefaultListingTimeout || ListingTimeoutOr(time.Second) != time.Second {
		t.Fatal("ListingTimeoutOr mismatch")
	}
	if _, err := PrepareListingDir("relative/path"); err == nil {
		t.Fatal("expected relative listing dir to fail")
	}
	dir := filepath.Join(t.TempDir(), "list")
	if got, err := PrepareListingDir(dir); err != nil || got != dir {
		t.Fatalf("PrepareListingDir = (%q, %v)", got, err)
	}
	if id, err := ListingProcessID(ids.NewSequence("abc"), nil); err != nil || id != "listing-abc-1" {
		t.Fatalf("ListingProcessID(seq) = (%q, %v)", id, err)
	}
	if id, err := ListingProcessID(nil, nil); err != nil || len(id) <= len("listing-") {
		t.Fatalf("ListingProcessID(uuid) = (%q, %v)", id, err)
	}
}
