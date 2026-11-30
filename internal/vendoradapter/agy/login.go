package agy

// The login probe: `agy models`, which asks the CLI itself whether it is signed
// in (VR-03). It makes no model call and never starts a login flow; signed out
// it prints a sign-in notice and exits 1. The host reads the exit code and that
// one notice and drops everything else: the model list is neither logged nor
// kept. Never probe with `agy -p ...`: signed out, that starts an interactive
// OAuth flow and waits.

import (
	"context"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// signedOutNotice is the text `agy models` prints when the CLI is signed out.
const signedOutNotice = "Please sign in"

// loginStatusArgs is the status command.
func loginStatusArgs() []string { return []string{"models"} }

// probeLogin runs the status command once under the caller's context, which
// carries the check limit. Only a clear answer is a login state: a zero exit is
// signed in, exit 1 with the sign-in notice is signed out, and anything else
// (another exit, no start, a timeout) is a typed error, never signed in.
func (a *Adapter) probeLogin(ctx context.Context, path string, home vendor.AccountHome) (vendor.LoginState, error) {
	res, err := vendor.RunStatusCommand(ctx, DefaultBinary, path, loginStatusArgs(), ProbeEnv(a.HostEnv, home), a.ProbeTimeout)
	if err != nil {
		return vendor.LoginUnknown, errcode.Wrap(errcode.CodeOf(err), "run agy login status command", err)
	}
	switch {
	case !res.Ran:
		return vendor.LoginUnknown, errcode.New(errcode.Unavailable, "agy login status command did not complete")
	case res.ExitCode == 0:
		return vendor.LoginActive, nil
	case res.ExitCode == 1 && strings.Contains(res.Stdout+res.Stderr, signedOutNotice):
		return vendor.LoginMissing, nil
	}
	return vendor.LoginUnknown, errcode.New(errcode.Unavailable, "agy login status command failed")
}
