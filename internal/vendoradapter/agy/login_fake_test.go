package agy

// The fake `agy acp --login` (this test binary re-execed), modelled on agy
// 1.5.18: the Google sign-in link on its own line, the paste prompt, then one
// line from stdin. The right code ends it with exit 0, another code with exit 1,
// and no code (a closed stdin or an empty line) with "login cancelled" and exit 1. The fake never prints
// the code it read.

import (
	"bufio"
	"errors"
	"io"
	"os"
	"strings"
)

const (
	loginArg = "--login"

	fakeLoginCode        = "fake-auth-code-4/0AbCdEf"
	fakeLoginChildPrefix = "/login/child:"
	// fakeLoginLinkPrefix is followed by the exact link line the fake prints.
	fakeLoginLinkPrefix = "/login/link:"
	// fakeLoginNoisePrefix is followed by a stderr line the fake prints before
	// the link.
	fakeLoginNoisePrefix = "/login/noise:"

	fakeLoginLink       = "https://accounts.google.com/o/oauth2/auth?client_id=fake&state=LOGINSTATE"
	fakeLoginPasteLine  = "Then paste the authorization code, or the full URL of the page you land on, and press Enter:"
	fakeLoginCancelLine = "login cancelled: no authorization code was entered"
	fakeLoginDoneLine   = "Signed in."
	fakeLoginBadLine    = "login failed: the code was not accepted"
)

// fakeLoginPrompts picks the link line the scenario prints and prints its
// stray stderr line, if any.
func fakeLoginPrompts(home string) (link string, ok bool) {
	link = fakeLoginLink
	if custom, found := strings.CutPrefix(home, fakeLoginLinkPrefix); found {
		link = custom
	}
	if noise, found := strings.CutPrefix(home, fakeLoginNoisePrefix); found {
		if _, err := os.Stderr.WriteString(noise + "\n"); err != nil {
			return "", false
		}
	}
	return link, true
}

func runFakeAgyLogin() int {
	if envHasPrefix("FUGUE_VAULT_KEY=") || envHasPrefix("FUGUE_TEST_OUTER_SECRET=") || !envHasPrefix("TERM=dumb") {
		writeOut("bad-login-env\n")
		return 3
	}
	home := agyHomeEnv()
	link, ok := fakeLoginPrompts(home)
	if !ok {
		return 3
	}
	writeOut(loginLinkPrompt + "\n\n  " + link + "\n\n" + fakeLoginPasteLine + "\n\n")
	if path, ok := strings.CutPrefix(home, fakeLoginChildPrefix); ok {
		spawnGroupChild(path)
	}
	line, err := bufio.NewReader(os.Stdin).ReadString('\n')
	// No code entered, whether stdin closed or Enter was pressed on an empty line.
	if (err != nil && (!errors.Is(err, io.EOF) || line == "")) || strings.TrimSpace(line) == "" {
		writeOut(fakeLoginCancelLine + "\n")
		return 1
	}
	if strings.TrimSpace(line) != fakeLoginCode {
		writeOut(fakeLoginBadLine + "\n")
		return 1
	}
	writeOut(fakeLoginDoneLine + "\n")
	return 0
}
