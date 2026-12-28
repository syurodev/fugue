package main

import (
	"errors"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendorstore"
	accountsv1 "github.com/syurodev/fugue/pkg/pb/fugue/accounts/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/accounts/v1/accountsv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// A stored session of an extra account on both hosts, and the model and command
// lists (FUG-621). No host API starts a session on such an account, so it is
// stored as an earlier host left it.

const (
	extraAccount        = "work"
	extraSession        = "contract-work"
	flagHomes           = "contract-homes-flag"
	answerHomes         = "contract-homes"
	extraAccountsNamed  = "[host.extra_accounts]\nclaude = [\"" + extraAccount + "\"]\n"
	extraAccountsConfig = "[host]\nmulti_account_enabled = true\nmulti_account_terms_accepted = true\n" + extraAccountsNamed
	// Without the acceptance of the terms the account is not one of the host.
	extraAccountsNotAccepted = "[host]\nmulti_account_enabled = true\n" + extraAccountsNamed
)

func accountSessionCases() []contractCase {
	return []contractCase{
		{name: "a session of an extra account", hostConfig: extraAccountsConfig, seed: seedExtraAccount, run: runExtraAccount, stored: goView, gaps: extraAccountGaps()},
		{name: "an account that was not opted into", hostConfig: extraAccountsNotAccepted, seed: seedVendor, run: runNotOptedIn},
	}
}

// The start of fugue-hostd is no activity of a session (docs/ports.md, FUG-693): the session the
// case seeded keeps its time, where the Go host gives it the time of its start.
func extraAccountGaps() []contractGap {
	listed := func(updatedAt string) string {
		return `{"sequence":"2","sessions":[{"createdAt":"2026-12-25T08:00:00.12Z","resumable":true,"rootName":"repo",` +
			`"sessionId":"contract-work","state":"detached","updatedAt":"` + updatedAt + `",` +
			`"vendor":"VENDOR_CLAUDE","workspaceId":"contract-ws-1"}]}`
	}
	return []contractGap{{step: "list", field: "message", goWant: listed("<observed>"), rustWant: listed("2026-12-25T08:00:00.12Z")}}
}

// noteVendorHome appends the config directory the vendor was started with.
func noteVendorHome() {
	f, err := os.OpenFile(besideWorkspace(answerHomes), os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		os.Exit(exitFailure)
	}
	home := ""
	for _, entry := range os.Environ() {
		if value, found := strings.CutPrefix(entry, "CLAUDE_CONFIG_DIR="); found {
			home = value
		}
	}
	_, err = f.WriteString("home=" + home + "\n")
	if errors.Join(err, f.Close()) != nil {
		os.Exit(exitFailure)
	}
}

func seedExtraAccount(t *testing.T, dataDir string) {
	t.Helper()
	// The vendor holds its init line until the first prompt: a host records the
	// commands of a line read beside the resume as "starting" or "ready", by
	// timing.
	seedVendor(t, dataDir)
	root := filepath.Dir(dataDir)
	// Both hosts ask the CLI of an account whether it is signed in.
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	testutil.WriteExecutable(t, filepath.Join(root, "b", app.VendorClaude), []byte("#!/bin/sh\nexec "+strconv.Quote(exe)+" \"$@\"\n"))
	for _, name := range []string{filepath.Join("h", fakeClaudeHome), filepath.Join("h", fakeLoggedIn), flagHomes} {
		if writeErr := os.WriteFile(filepath.Join(root, name), nil, 0o600); writeErr != nil {
			t.Fatal(writeErr)
		}
	}
	store, done := goVendor(t, dataDir)
	defer done()
	err = store.CreateSession(t.Context(), &vendorstore.Session{
		ID: extraSession, Vendor: app.VendorClaude, AccountID: extraAccount, Role: "assistant", State: "starting",
		WorkspaceID: contractWorkspace, WorkspaceRoot: rootRepo, ResumeHandle: "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
	})
	if err != nil {
		t.Fatalf("CreateSession: %v", err)
	}
}

// models and commands say whether the call was refused.
func (h *contractHost) models(client vendorServiceClient, step, account string) bool {
	h.t.Helper()
	return contractCall(h, step, client.ListVendorModels, &vendorsv1.ListVendorModelsRequest{Vendor: claude, AccountId: account}) == nil
}

func (h *contractHost) commands(client vendorServiceClient, step, id string) bool {
	h.t.Helper()
	return contractCall(h, step, client.ListCommands, &vendorsv1.ListCommandsRequest{SessionId: id}) == nil
}

func runExtraAccount(h *contractHost) {
	conn, client := h.vendorClient()
	h.unlock(conn)
	contractCall(h, "list", client.ListSessions, &vendorsv1.ListSessionsRequest{})
	h.served(h.models(client, "models", ""))
	h.served(h.models(client, "models of the account", extraAccount))
	h.models(client, "models by the default name", "default")
	h.models(client, "models of nobody", unknownSession)
	contractCall(h, "models of no vendor", client.ListVendorModels, &vendorsv1.ListVendorModelsRequest{})
	h.commands(client, "commands of a stopped session", extraSession)
	h.commands(client, "commands of nobody", unknownSession)

	// A login of the machine's own account holds no extra account back, as
	// their homes are apart: the session is resumed and sent to while it runs.
	logins := accountsv1connect.NewAccountServiceClient(conn.hc, probeBaseURL)
	h.served(contractCall(h, "start a login", logins.StartLogin, &accountsv1.StartLoginRequest{Vendor: claude}) == nil)

	h.served(contractCall(h, "resume", client.ResumeSession, &vendorsv1.ResumeSessionRequest{
		CommandId: "work-resume", SessionId: extraSession, WorkspaceId: contractWorkspace,
	}) == nil)
	h.awaitState(client, "ready")
	send := func(step, command, text string) {
		h.served(contractCall(h, step, client.Send, &vendorsv1.SendRequest{CommandId: command, SessionId: extraSession, Text: text}) == nil)
		h.awaitState(client, "ready")
	}
	send("send", "work-send", contractReply)
	h.served(h.commands(client, "commands", extraSession))
	contractCall(h, "close", client.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: "work-close", SessionId: extraSession})
	h.awaitState(client, "closed")
	h.commands(client, "commands when closed", extraSession)
	send("send when closed", "work-send-closed", contractReply+" after the close")
	contractCall(h, "list when resumed by a send", client.ListSessions, &vendorsv1.ListSessionsRequest{})
	contractCall(h, "close again", client.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: "work-close-again", SessionId: extraSession})
	h.awaitState(client, "closed")
	// It was under way all the while: a login that had ended could not be canceled.
	h.served(contractCall(h, "cancel the login", logins.CancelLogin, &accountsv1.CancelLoginRequest{Vendor: claude}) == nil)

	// Each run of the session was given the account's own home.
	raw, err := os.ReadFile(filepath.Join(filepath.Dir(h.dataDir), answerHomes))
	if err != nil {
		h.t.Fatalf("the vendor of the %s host noted no home: %v", h.kind, err)
	}
	homes := strings.ReplaceAll(string(raw), h.dataDir, "<data>")
	want := strings.Repeat("home=<data>/vendor-homes/claude/"+extraAccount+"\n", 2)
	if homes != want {
		h.t.Fatalf("the vendor of the %s host got %q", h.kind, homes)
	}
	h.record("homes", homes)
}

func runNotOptedIn(h *contractHost) {
	conn, client := h.vendorClient()
	h.unlock(conn)
	h.models(client, "models of the account", extraAccount)
}
