package vendor

// The quota-reading port: a vendor whose CLI states the account's quota by a
// one-shot command (agy's `-p /usage`) implements QuotaReader. The host calls
// it only after a check found the login signed in, and records what it returns
// on the account; claude and codex report quota inside their sessions instead.

import (
	"context"
	"strings"
	"unicode"
)

// QuotaOutputLimit caps what a quota command may print. The document is a few
// short buckets; anything past the cap is not a quota report.
const QuotaOutputLimit = 64 << 10

// Bounds on the vendor text carried next to a window. Both are display text
// from the vendor and are never used as a key.
const (
	MaxQuotaGroupRunes = 40
	MaxQuotaLabelRunes = 24
)

// QuotaReading is what one quota command found. Known is false when the CLI
// said nothing usable (it printed something else, or exited in a way that says
// nothing): the account keeps what it knew. A known reading with Complete set
// and no windows means the login has no quota.
type QuotaReading struct {
	Known bool
	Limit RateLimit
}

// QuotaReader is the port of an adapter that can read the account's quota
// without a session.
type QuotaReader interface {
	// ReadQuota runs the vendor's quota command once under the caller's
	// context. The caller must have just seen the login signed in: a command
	// that starts a sign-in flow when signed out must never run otherwise.
	// An error is a typed failure to run the command at all, such as a
	// timeout; it never fails the login check.
	ReadQuota(ctx context.Context, home AccountHome) (QuotaReading, error)
}

// SanitizeQuotaText turns vendor display text into one plain line: runs of
// whitespace collapse to one space, control, format (bidi and zero-width),
// private-use and invalid characters drop out, the ends are trimmed and the
// result is cut at maxRunes. The scan stops once the cap is passed, so a huge
// string costs a bounded amount of work.
func SanitizeQuotaText(raw string, maxRunes int) string {
	var b strings.Builder
	runes := 0
	pendingSpace := false
	for _, r := range raw {
		switch {
		case unicode.IsSpace(r):
			pendingSpace = runes > 0
			continue
		case r == unicode.ReplacementChar, unicode.IsControl(r), unicode.Is(unicode.Cf, r), unicode.Is(unicode.Co, r):
			continue
		}
		if runes >= maxRunes {
			break
		}
		if pendingSpace {
			if runes+1 >= maxRunes {
				break
			}
			b.WriteByte(' ')
			runes++
			pendingSpace = false
		}
		b.WriteRune(r)
		runes++
	}
	return b.String()
}
