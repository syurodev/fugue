package app

import (
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/sshconn"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/uiactions"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	uiWS1  = "ws-1"
	uiWS2  = "ws-2"
	uiSess = "session-ui-1"
)

type uiHost struct {
	hp   *HostProcess
	svc  *uiactions.Service
	clk  *clock.Fake
	logs *testutil.SyncBuffer
	ssh  *SSHConfigService
}

// newUIHost starts a host with an unlocked vault and builds the ui service the
// way production does (same adapters, same screens) over fake session records.
func newUIHost(t *testing.T) *uiHost {
	t.Helper()
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	hp := startAppStateHost(t, cheapVaultDataDir(t), clk)
	closeAppStateHost(t, hp)
	unlockCheapVault(t, hp)
	records := &fakeSessionRecords{sessions: map[string]vendorstore.Session{
		uiSess:         {ID: uiSess, Vendor: VendorClaude, State: vendorstore.StateStarting, WorkspaceID: uiWS1},
		"session-ui-2": {ID: "session-ui-2", Vendor: VendorClaude, State: vendorstore.StateStarting, WorkspaceID: uiWS2},
	}}
	logs := &testutil.SyncBuffer{}
	svc, err := uiactions.New(&uiactions.Options{
		Clock: clk, IDs: ids.NewSequence("ui-req-"), Sessions: uiSessions{records: records}, Windows: uiWindows{hub: hp.rt.hub},
		Auditor: uiAudit{logger: slog.New(slog.NewTextHandler(logs, nil))}, Redactor: uiRedactor{t: hp.rt.transcripts}, Vault: uiVault{v: hp.vault},
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := svc.Registry().RegisterModule("ssh", []uiactions.Screen{sshUIScreen(hp.rt.sshService)}); err != nil {
		t.Fatal(err)
	}
	if err := svc.Registry().RegisterModule("database", []uiactions.Screen{databaseUIScreen(hp.rt.databaseService, hp.rt.sshService)}); err != nil {
		t.Fatal(err)
	}
	if err := svc.Registry().RegisterModule("secrets", []uiactions.Screen{secretsUIScreen()}); err != nil {
		t.Fatal(err)
	}
	return &uiHost{hp: hp, svc: svc, clk: clk, logs: logs, ssh: hp.rt.sshService}
}

func (h *uiHost) window(t *testing.T) *Subscription {
	t.Helper()
	sub, err := h.hp.rt.hub.Subscribe(t.Context(), SubscribeParams{Principal: string(KindApp), Topic: uiTopicName(uiWS1)})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(sub.Close)
	return sub
}

func (h *uiHost) prefill(t *testing.T, draft uiactions.Draft) (uiactions.Result, error) {
	t.Helper()
	h.clk.Advance(uiactions.RateWindow)
	res, err := h.svc.Prefill(t.Context(), uiSess, uiScreenSSHConfig, draft)
	if err != nil {
		return res, fmt.Errorf("prefill: %w", err)
	}
	return res, nil
}

// prefillDB is prefill for the Database screen of the same session.
func (h *uiHost) prefillDB(t *testing.T, draft uiactions.Draft) error {
	t.Helper()
	h.clk.Advance(uiactions.RateWindow)
	if _, err := h.svc.Prefill(t.Context(), uiSess, uiScreenDatabase, draft); err != nil {
		return fmt.Errorf("prefill the database screen: %w", err)
	}
	return nil
}

func (h *uiHost) saveSSH(t *testing.T, name string, scope SSHScope, mutate func(c *SSHConfig), secret string) SSHConfig {
	t.Helper()
	cfg := sshTestConfig(name)
	cfg.Scope = scope
	if mutate != nil {
		mutate(&cfg)
	}
	saved, err := h.ssh.Save(t.Context(), testAppPrincipal, &SSHSaveInput{Config: cfg, Secret: redact.NewSecret(secret)})
	if err != nil {
		t.Fatal(err)
	}
	return saved
}

func wantUIRefusal(t *testing.T, err error, code uiactions.Code) {
	t.Helper()
	var refused *uiactions.Error
	if !errors.As(err, &refused) || refused.Code != code || refused.Field != "" {
		t.Fatalf("error = %v, want %s on no field", err, code)
	}
}

func TestUIAE05SSHScreenRefusesHostileValues(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	bad := map[string]uiactions.Draft{
		"option host":         {fHost: "-oProxyCommand=touch /tmp/x"},
		"space in a host":     {fHost: "a b"},
		"tab in a host":       {fHost: "a\tb"},
		"newline in a host":   {fHost: newlineText},
		"bidi in a host":      {fHost: "bastion.example.com\u202e"},
		"colon in a hostname": {fHost: "a:b"},
		"empty host":          {fHost: ""},
		"option user":         {fUser: optionHost},
		"space in a user":     {fUser: "de ploy"},
		"control in a user":   {fUser: "dep\x07loy"},
		"relative key path":   {fKeyPath: "id_ed25519"},
		"parent key path":     {fKeyPath: "../id"},
		"bidi key path":       {fKeyPath: "/home/u/\u202eid"},
		"name with margins":   {fName: " padded"},
		"port out of range":   {fPort: json.Number("70000")},
		"auth in lower case":  {fAuth: "key_file"},
	}
	for name, draft := range bad {
		_, err := h.prefill(t, draft)
		var refused *uiactions.Error
		if !errors.As(err, &refused) || refused.Code != uiactions.CodeInvalidValue {
			t.Errorf("%s: error = %v, want invalid_value", name, err)
		}
	}
	good := uiactions.Draft{
		fName: "staging bastion", fHost: "bastion.example.com", fPort: json.Number("2222"), fUser: testSSHUser,
		fAuth: authKeyFile, fKeyPath: "~/.ssh/id_ed25519", fSaveMode: saveUntil, fScope: scopeWorkspace,
	}
	win := h.window(t)
	res, err := h.prefill(t, good)
	if err != nil || res.Status != uiactions.StatusDelivered {
		t.Fatalf("a good draft = %+v, %v", res, err)
	}
	ev, _ := win.Next(t.Context())
	var req uiactions.Request
	if err := json.Unmarshal(ev.Payload, &req); err != nil || req.Draft[fHost] != "bastion.example.com" || req.Draft[fPort] != "2222" || req.Screen != uiScreenSSHConfig {
		t.Fatalf("event = %+v, %v", req, err)
	}
	if want := VendorClaude + " #ui-1"; req.SessionLabel != want {
		t.Fatalf("session label = %q, want %q derived from the vendor and the session", req.SessionLabel, want)
	}
}

func TestUIAE17SSHScreenRestrictions(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	h.saveSSH(t, nameBastion, SSHScope{Kind: sshconn.ScopeWorkspace, WorkspaceID: uiWS1}, nil, "")
	h.saveSSH(t, "twin", SSHScope{Kind: sshconn.ScopeGlobal}, nil, "")
	h.saveSSH(t, "twin", SSHScope{Kind: sshconn.ScopeWorkspace, WorkspaceID: uiWS1}, nil, "")
	h.saveSSH(t, "chained", SSHScope{Kind: sshconn.ScopeGlobal}, func(c *SSHConfig) {
		jump := h.saveSSH(t, "inner", SSHScope{Kind: sshconn.ScopeGlobal}, nil, "")
		c.ProxyJumpID = jump.ID
	}, "")
	h.saveSSH(t, "foreign", SSHScope{Kind: sshconn.ScopeWorkspace, WorkspaceID: uiWS2}, nil, "")

	for name, draft := range map[string]uiactions.Draft{
		"global scope":             {fScope: "Global"},
		"scope in lower case":      {fScope: string(sshconn.ScopeWorkspace)},
		"save forever":             {fSaveMode: saveForever},
		"key path with agent":      {fAuth: "AGENT", fKeyPath: sampleKeyPath},
		"key path with a password": {fAuth: "PASSWORD", fKeyPath: sampleKeyPath},
		"jump that is missing":     {fProxyJump: nameNobody},
		"jump of a workspace":      {fProxyJump: "foreign"},
		"jump with its own one":    {fProxyJump: "chained"},
		"jump that is ambiguous":   {fProxyJump: "twin"},
	} {
		_, err := h.prefill(t, draft)
		var refused *uiactions.Error
		if !errors.As(err, &refused) || refused.Code != uiactions.CodeInvalidValue {
			t.Errorf("%s: error = %v, want invalid_value", name, err)
		}
	}
	for name, draft := range map[string]uiactions.Draft{
		"workspace scope": {fScope: scopeWorkspace},
		"never":           {fSaveMode: saveNever},
		"until restart":   {fSaveMode: saveUntil},
		"known jump":      {fProxyJump: nameBastion},
		"key file":        {fAuth: authKeyFile, fKeyPath: sampleKeyPath},
		"key path alone":  {fKeyPath: sampleKeyPath},
	} {
		if _, err := h.prefill(t, draft); err != nil {
			t.Errorf("%s: %v", name, err)
		}
	}
	// A password or passphrase can never be sent, by any spelling.
	for _, name := range []string{fPassword, "passphrase", "ssh_password", "token", "secret", "key_material"} {
		_, err := h.prefill(t, uiactions.Draft{name: "x"})
		wantUIRefusal(t, err, uiactions.CodeSecretField)
	}
	for _, name := range []string{fLabel, fEnvironment, fColor, fSSLMode, fComment} {
		_, err := h.prefill(t, uiactions.Draft{name: "x"})
		wantUIRefusal(t, err, uiactions.CodeUnknownField)
	}
}

func TestUIAE17KnownSecretValuesAreRefusedByTheRealRedactor(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	h.saveSSH(t, "keyed", SSHScope{Kind: sshconn.ScopeGlobal}, nil, testSSHCanary)
	for _, draft := range []uiactions.Draft{
		{fName: testSSHCanary},
		{fName: "before " + testSSHCanary + " after"},
		{fUser: testSSHCanary},
	} {
		_, err := h.prefill(t, draft)
		var refused *uiactions.Error
		if !errors.As(err, &refused) || refused.Code != uiactions.CodeSecretField || refused.Field == "" {
			t.Fatalf("draft %v: error = %v, want secret_field on a named field", draft, err)
		}
		if strings.Contains(err.Error(), testSSHCanary) {
			t.Fatalf("the refusal repeats the secret: %v", err)
		}
	}
	if _, err := h.prefill(t, uiactions.Draft{fName: plainText}); err != nil {
		t.Fatal(err)
	}
}

func TestUIAE17SSHScreenWaitsForTheVault(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	h.hp.Vault().Lock()
	_, err := h.prefill(t, uiactions.Draft{fName: "x"})
	wantUIRefusal(t, err, uiactions.CodeVaultLocked)
	h.clk.Advance(uiactions.RateWindow)
	_, err = h.svc.Open(t.Context(), uiSess, uiScreenSSHConfig, "")
	wantUIRefusal(t, err, uiactions.CodeVaultLocked)
	// The Secrets screen shows metadata while the vault is locked, so it opens.
	h.clk.Advance(uiactions.RateWindow)
	if res, err := h.svc.Open(t.Context(), uiSess, uiScreenSecretList, ""); err != nil || res.Status != uiactions.StatusNoWindow {
		t.Fatalf("open secrets.list = %+v, %v", res, err)
	}
}

func TestUIAE04SSHItemsAreVisibleInTheSessionsWorkspaceOnly(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	own := h.saveSSH(t, "own", SSHScope{Kind: sshconn.ScopeWorkspace, WorkspaceID: uiWS1}, nil, "")
	global := h.saveSSH(t, "shared", SSHScope{Kind: sshconn.ScopeGlobal}, nil, "")
	foreign := h.saveSSH(t, "foreign", SSHScope{Kind: sshconn.ScopeWorkspace, WorkspaceID: uiWS2}, nil, "")
	win := h.window(t)
	open := func(id string) error {
		h.clk.Advance(uiactions.RateWindow)
		if _, err := h.svc.Open(t.Context(), uiSess, uiScreenSSHConfig, id); err != nil {
			return fmt.Errorf("open: %w", err)
		}
		return nil
	}
	wantUIRefusal(t, open(foreign.ID), uiactions.CodeItemNotVisible)
	wantUIRefusal(t, open("no-such-id"), uiactions.CodeItemNotVisible)
	if !nothingPending(win) {
		t.Fatal("a refused open reached the window")
	}
	// nothingPending closes the subscription it probes; listen again.
	win = h.window(t)
	for _, id := range []string{own.ID, global.ID} {
		if err := open(id); err != nil {
			t.Fatalf("open %s: %v", id, err)
		}
		ev, _ := win.Next(t.Context())
		var req uiactions.Request
		if err := json.Unmarshal(ev.Payload, &req); err != nil || req.ItemID != id || req.Kind != uiactions.KindOpen {
			t.Fatalf("event = %+v, %v", req, err)
		}
	}
	// The secrets screen has no item kind: an item id is refused.
	h.clk.Advance(uiactions.RateWindow)
	_, err := h.svc.Open(t.Context(), uiSess, uiScreenSecretList, own.ID)
	wantUIRefusal(t, err, uiactions.CodeInvalidValue)
}

func TestUIAE11NoValueReachesTheLogsOrTheAudit(t *testing.T) {
	t.Parallel()
	h := newUIHost(t)
	const canary = "canary-host-5521"
	if _, err := h.prefill(t, uiactions.Draft{fName: canary, fHost: canary + ".internal", fKeyPath: "/home/" + canary + "/id", fUser: canary}); err != nil {
		t.Fatal(err)
	}
	if _, err := h.prefill(t, uiactions.Draft{fName: canary, fHost: "-" + canary}); err == nil {
		t.Fatal("a bad host passed")
	}
	logged := h.logs.String()
	if strings.Contains(logged, canary) {
		t.Fatalf("a value reached the audit log:\n%s", logged)
	}
	for _, want := range []string{"audit=uiactions", "screen=ssh.config", "kind=prefill", fHost, fKeyPath, "result=no_window", "result=invalid_value"} {
		if !strings.Contains(logged, want) {
			t.Fatalf("the audit line lacks %q:\n%s", want, logged)
		}
	}
}
