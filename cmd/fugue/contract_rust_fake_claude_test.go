package main

import (
	"bufio"
	"context"
	"os"

	"github.com/syurodev/fugue/internal/testutil"
)

// The CLI's own login and status commands as this test binary plays them, for
// both hosts of the contract suite (FUG-626). It runs only against a home made
// for a test.

const (
	fakeClaudeHome = ".fake-claude-home"
	fakeLoggedIn   = "logged-in"
	// fakeHoldPrompt holds the login's first line while the file exists, so
	// that a subscriber has taken the event before it.
	fakeHoldPrompt = "hold-prompt"
	fakeGoodCode   = "good-code"
	fakePrompt     = "Open https://example.test/oauth?a=1&b=2 and paste the code\n"
)

// playFakeClaudeAuth answers `auth status` and `auth login`; it exits itself
// with any code but 0.
func playFakeClaudeAuth(args []string) bool {
	if !fakeClaudeAuth(args) {
		os.Exit(exitFailure)
	}
	return true
}

func fakeClaudeAuth(args []string) bool {
	path, err := os.UserHomeDir()
	if err != nil || len(args) < 3 {
		return false
	}
	home, err := os.OpenRoot(path)
	if err != nil || !fakeHas(home, fakeClaudeHome) {
		return false
	}
	switch args[2] {
	case "status":
		return fakeStatus(home)
	case "login":
		return fakeLogin(home)
	}
	return false
}

func fakeHas(home *os.Root, name string) bool {
	_, err := home.Stat(name)
	return err == nil
}

// fakeStatus is true only when it says it is logged in.
func fakeStatus(home *os.Root) bool {
	in := fakeHas(home, fakeLoggedIn)
	answer := `{"loggedIn":false}`
	if in {
		answer = `{"loggedIn":true,"authMethod":"claude.ai","email":"someone@example.com"}`
	}
	_, err := os.Stdout.WriteString(answer + "\n")
	return in && err == nil
}

func fakeLogin(home *os.Root) bool {
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	defer cancel()
	released := func() bool { return !fakeHas(home, fakeHoldPrompt) }
	if err := testutil.WaitFor(ctx, "the release of the prompt", released); err != nil {
		return false
	}
	if _, err := os.Stdout.WriteString(fakePrompt); err != nil {
		return false
	}
	lines := bufio.NewScanner(os.Stdin)
	for lines.Scan() {
		if lines.Text() == fakeGoodCode {
			return home.WriteFile(fakeLoggedIn, nil, 0o600) == nil
		}
		if _, err := os.Stderr.WriteString("try again\n"); err != nil {
			return false
		}
	}
	return true
}
