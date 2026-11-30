package appwin

import (
	"fmt"
	"time"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/accounts"
	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
)

// accountStaleAfter is how old the newest login check may be before opening
// the pane checks again (FUG-127).
const accountStaleAfter = time.Minute

// The login chip texts.
const (
	chipNotInstalled = "Not installed"
	chipNeedsSignIn  = "Needs sign-in"
	chipChecking     = "Checking…"
	chipCouldntCheck = "Couldn't check"
	chipSignedIn     = "Signed in"
)

// loginChip is the one login status a card shows, with what it offers.
type loginChip struct {
	Tag kit.TagProps
	// Retry offers a per-vendor check; SignIn offers the existing sign-in flow.
	Retry, SignIn bool
	// Hint is a muted line under the header that replaces the quota rows: a
	// vendor with no CLI or no answer has no quota to show.
	Hint string
}

// accountLoginChip picks the card's single login chip. When several states
// apply, the first wins: not installed, needs sign-in, paused, checking,
// couldn't check, signed in. The client only displays what the host reports;
// checking and checkErr are the pane's own request state.
func accountLoginChip(acc *client.Account, now time.Time, checking, checkErr bool) loginChip {
	state := accounts.NormalizeState(acc.State)
	switch {
	case acc.CLI == client.AccountCLINotInstalled:
		return loginChip{
			Tag:  kit.TagProps{Text: chipNotInstalled, Variant: kit.TagNeutral},
			Hint: fmt.Sprintf("The %s CLI was not found on PATH. Install it, then press Refresh.", acc.Vendor),
		}
	case state == client.AccountStateNeedsLogin:
		return loginChip{Tag: kit.TagProps{Text: chipNeedsSignIn, Variant: kit.TagStatus, Status: theme.StatusDanger}, SignIn: true}
	case state == client.AccountStatePaused:
		return loginChip{Tag: kit.TagProps{Text: formatPausedChip(acc.PausedUntil, now), Variant: kit.TagStatus, Status: theme.StatusWarning}}
	case acc.CheckedAt == "" && !acc.CheckFailed && (checking || !checkErr):
		return loginChip{Tag: kit.TagProps{Text: chipChecking, Variant: kit.TagNeutral, Busy: true}}
	case acc.CheckFailed || acc.CheckedAt == "" || state != client.AccountStateOK:
		return loginChip{
			Tag:   kit.TagProps{Text: chipCouldntCheck, Variant: kit.TagNeutral},
			Retry: true,
			Hint:  couldntCheckHint(acc, now),
		}
	default:
		return loginChip{Tag: kit.TagProps{Text: chipSignedIn, Variant: kit.TagStatus, Status: theme.StatusSuccess, Icon: kit.IconCheck}}
	}
}

// couldntCheckHint says why the check failed, as far as the host reported it,
// and what the last known login was.
func couldntCheckHint(acc *client.Account, now time.Time) string {
	last := "Last known: " + lastKnownLogin(acc, now) + "."
	if acc.CheckOutcome == client.CheckOutcomeTimedOut {
		return fmt.Sprintf("The %s CLI did not answer within 10s. %s", acc.Vendor, last)
	}
	return fmt.Sprintf("Couldn't read %s's sign-in status. %s", acc.Vendor, last)
}

// lastKnownLogin words the login the host last stated and how long ago.
func lastKnownLogin(acc *client.Account, now time.Time) string {
	var what string
	switch acc.Login {
	case client.AccountLoginLoggedIn:
		what = "signed in"
	case client.AccountLoginLoggedOut:
		what = "signed out"
	default:
		return "not known"
	}
	if age := formatAge(acc.CheckedAt, now); age != "" {
		return what + " (" + age + ")"
	}
	return what
}

// checkedLabel is the muted "checked <age>" text of the card header, or ""
// when the host has no check time or the card's last check failed (its hint
// carries the age of the last known state).
func checkedLabel(acc *client.Account, now time.Time) string {
	if acc.CheckFailed {
		return ""
	}
	age := formatAge(acc.CheckedAt, now)
	if age == "" {
		return ""
	}
	return "checked " + age
}

// formatAge words how long ago an RFC 3339 time was: "just now", "2m ago",
// "3h ago", "2d ago". It is empty for a time that does not parse.
func formatAge(rfc3339 string, now time.Time) string {
	t, err := time.Parse(time.RFC3339Nano, rfc3339)
	if err != nil {
		return ""
	}
	d := now.Sub(t)
	switch {
	case d < time.Minute:
		return "just now"
	case d < time.Hour:
		return fmt.Sprintf("%dm ago", int(d/time.Minute))
	case d < 24*time.Hour:
		return fmt.Sprintf("%dh ago", int(d/time.Hour))
	default:
		return fmt.Sprintf("%dd ago", int(d/(24*time.Hour)))
	}
}

// accountsStale reports whether opening the pane should check the vendors:
// the newest check is older than accountStaleAfter, or there is none.
func accountsStale(newest, now time.Time) bool {
	return newest.IsZero() || now.Sub(newest) > accountStaleAfter
}
