package agy

// The login command (FUG-129, VR-03): `agy acp --login`, the CLI's own Google
// sign-in. It prints a sign-in link, then waits on stdin for the authorization
// code (or the full URL of the page the user lands on) and ends: exit 0 once
// the sign-in is saved, exit 1 with "login cancelled" when no code arrives.
// The host relays the pasted code to that stdin pipe (vendor.LoginCommand's
// AcceptsCode, the same relay as claude), opens nothing itself, and never reads
// the sign-in agy saves in the OS keyring: a login counts only after the status
// probe says signed in. Because that keyring is the machine's, this is the
// machine-wide agy login, not one isolated per Fugue account (FUG-130).
//
// What agy prints is untrusted data. The one thing the host narrows is the
// link: after agy's own "Open this link" prompt, the first URL-bearing line that
// is a single https link to an allowlisted Google sign-in host reaches the app.
// Every other line that carries a URL is withheld, so the app never offers
// arbitrary text as a link.

import (
	"context"
	"net/url"
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	// loginLinkPrompt is the line agy prints right before its sign-in link
	// (measured on agy 1.5.18 and 1.5.30).
	loginLinkPrompt = "Open this link in a browser to log in with Google:"

	// loginLinkMaxBytes bounds the link; agy's own link is under 1 KiB.
	loginLinkMaxBytes = 2048

	// loginLinkRejected replaces a link line that failed the check. It is fixed
	// text: nothing of the rejected line is repeated.
	loginLinkRejected = "Fugue did not recognize the sign-in link agy printed. Cancel and try again."

	// urlMarker is what makes a line carry a link.
	urlMarker = "://"

	// loginLineBuffer bounds the lines held for the relay, like the login runner.
	loginLineBuffer = 64
)

// loginLinkHosts are the hosts a sign-in link may point at.
func loginLinkHosts() []string { return []string{"accounts.google.com"} }

// loginArgs is the CLI's own login command; never the flags that widen
// permissions (VR-04).
func loginArgs() []string { return []string{acpSubcommand, "--login"} }

// LoginCommand implements vendor.LoginStarter: agy takes the pasted code on
// stdin.
func (a *Adapter) LoginCommand() vendor.LoginCommand {
	return vendor.LoginCommand{AcceptsCode: true}
}

// StartLogin implements vendor.LoginStarter.
func (a *Adapter) StartLogin(ctx context.Context, home vendor.AccountHome) (vendor.LoginRun, error) {
	path, err := a.resolveStartBinary(ctx, home)
	if err != nil {
		return nil, err
	}
	clk := a.Clock
	if clk == nil {
		clk = clock.Real{}
	}
	idGen := a.IDs
	if idGen == nil {
		idGen = ids.NewUUIDv7(clk, ids.CryptoRandom{})
	}
	scope, err := idGen.NewID()
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "allocate an agy login identity", err)
	}
	probe := a.SystemdProbe
	if probe == nil {
		probe = process.NewSystemdProbe()
	}
	run, err := vendor.StartLoginProcess(ctx, &vendor.LoginOptions{
		Name:          DefaultBinary,
		Path:          path,
		Args:          loginArgs(),
		Env:           ProbeEnv(a.HostEnv, home),
		SessionID:     scope,
		XDGRuntimeDir: a.XDGRuntimeDir,
		Probe:         probe,
		Clock:         clk,
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "run agy login command", err)
	}
	filtered := &linkFilteredRun{LoginRun: run, lines: make(chan string, loginLineBuffer)}
	// The task ends when the process's streams end, which the process end and
	// Stop both cause; the context only carries the task's name and values.
	supervise.Go(context.WithoutCancel(ctx), "agy.login-link", func(context.Context) error {
		filtered.relay(run.Lines())
		return nil
	})
	return filtered, nil
}

// linkFilteredRun is the login run whose printed lines pass the sign-in link
// check; stdin, the end and the stop order are the process's own.
type linkFilteredRun struct {
	vendor.LoginRun
	lines chan string
}

// Lines implements vendor.LoginRun.
func (r *linkFilteredRun) Lines() <-chan string { return r.lines }

// relay passes the lines the check lets through until src closes, then closes
// the filtered stream. A line no consumer has room for is dropped, as in the
// login runner.
func (r *linkFilteredRun) relay(src <-chan string) {
	defer close(r.lines)
	var check linkCheck
	for line := range src {
		out, keep := check.next(line)
		if !keep {
			continue
		}
		select {
		case r.lines <- out:
		default:
		}
	}
}

// linkCheck is the structure check over agy's printed lines.
type linkCheck struct {
	stage    linkStage
	rejected bool // the app was already told about a link that failed the check
}

type linkStage int

const (
	awaitPrompt linkStage = iota // before agy's "Open this link" prompt
	awaitLink                    // the prompt was seen; the first valid link is offered
	linkDone                     // the link was handled; no further link is offered
)

// next decides what the app sees of one printed line.
func (c *linkCheck) next(line string) (string, bool) {
	trimmed := strings.TrimSpace(line)
	switch c.stage {
	case awaitPrompt:
		if trimmed == loginLinkPrompt {
			c.stage = awaitLink
			return line, true
		}
	case awaitLink:
		// agy's stdout and stderr reach the host as separate streams, so another
		// line can land between the prompt and the link: a line without a URL
		// passes as the text it is, and a URL that fails the check is withheld
		// (the app is told once) without ending the wait for the real link.
		if !strings.Contains(line, urlMarker) {
			return line, true
		}
		if isSignInLink(trimmed) {
			c.stage = linkDone
			return line, true
		}
		if c.rejected {
			return "", false
		}
		c.rejected = true
		return loginLinkRejected, true
	case linkDone:
	}
	return line, !strings.Contains(line, urlMarker)
}

// isSignInLink reports whether s is a single https link to an allowlisted
// sign-in host, with no credentials and no unusual port.
func isSignInLink(s string) bool {
	if len(s) > loginLinkMaxBytes {
		return false
	}
	if !printableASCII(s) {
		return false
	}
	u, err := url.Parse(s)
	if err != nil || u.Scheme != "https" || u.User != nil {
		return false
	}
	if port := u.Port(); port != "" && port != "443" {
		return false
	}
	return slices.Contains(loginLinkHosts(), strings.ToLower(u.Hostname()))
}

// printableASCII reports whether s has no space, control or non-ASCII byte.
func printableASCII(s string) bool {
	for i := range len(s) {
		if s[i] <= 0x20 || s[i] > 0x7e {
			return false
		}
	}
	return true
}
