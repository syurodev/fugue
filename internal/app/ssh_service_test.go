package app

import (
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/sshconn"
)

const (
	testSSHUser   = "deploy"
	testSSHCanary = "ssh-canary-passphrase-246810"
)

func sshTestConfig(name string) SSHConfig {
	return SSHConfig{
		Name: name, Host: "bastion.example.internal", Port: 22, User: testSSHUser, Auth: "KEY_FILE",
		KeyPath: "~/.ssh/id_ed25519", SaveMode: "FOREVER", Scope: SSHScope{Kind: sshconn.ScopeGlobal},
	}
}

// A FOREVER secret goes through the secret service: it is a named secret
// "ssh.<id>", the redactor learns it, and deleting the configuration removes it.
func TestSSHConfigServiceStoresSecretThroughSecretService(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	hp := startAppStateHost(t, cheapVaultDataDir(t), clk)
	closeAppStateHost(t, hp)
	ctx := t.Context()
	unlockCheapVault(t, hp)
	svc, err := hp.rt.SSHConfigService()
	if err != nil {
		t.Fatal(err)
	}
	secrets, err := hp.rt.SecretService()
	if err != nil {
		t.Fatal(err)
	}

	saved, err := svc.Save(ctx, testAppPrincipal, &SSHSaveInput{Config: sshTestConfig("bastion"), Secret: redact.NewSecret(testSSHCanary)})
	if err != nil || !saved.HasSecret {
		t.Fatalf("Save = %+v, %v", saved, err)
	}
	assertSSHSecretStored(t, hp, secrets, saved.ID)
	res, err := svc.Delete(ctx, testAppPrincipal, saved.ID, "", false)
	if err != nil || !res.Deleted {
		t.Fatalf("Delete = %+v, %v", res, err)
	}
	if metas, listErr := secrets.ListSecrets(ctx, testAppPrincipal, "", ""); listErr != nil || len(metas) != 0 {
		t.Fatalf("secret outlived its configuration: %+v, %v", metas, listErr)
	}
}

func assertSSHSecretStored(t *testing.T, hp *HostProcess, secrets *SecretService, configID string) {
	t.Helper()
	metas, err := secrets.ListSecrets(t.Context(), testAppPrincipal, "", "")
	if err != nil || len(metas) != 1 || metas[0].Name != "ssh."+configID {
		t.Fatalf("secret store = %+v, %v", metas, err)
	}
	if got := hp.rt.transcripts.redactor.Redact("passphrase " + testSSHCanary); strings.Contains(got, testSSHCanary) {
		t.Fatalf("redactor did not learn the SSH secret: %q", got)
	}
}

func TestSSHConfigServiceRequiresAppPrincipal(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	hp := startAppStateHost(t, cheapVaultDataDir(t), clk)
	closeAppStateHost(t, hp)
	ctx := t.Context()
	unlockCheapVault(t, hp)
	svc, err := hp.rt.SSHConfigService()
	if err != nil {
		t.Fatal(err)
	}
	cli := string(KindCLI)
	checks := map[string]error{}
	_, checks["List"] = svc.List(ctx, cli, "")
	_, checks["Get"] = svc.Get(ctx, cli, "x", "")
	_, checks["Save"] = svc.Save(ctx, cli, &SSHSaveInput{Config: sshTestConfig("a")})
	_, checks["Delete"] = svc.Delete(ctx, cli, "x", "", true)
	_, checks["Duplicate"] = svc.Duplicate(ctx, cli, "x", "", "")
	_, checks["ImportCandidates"] = svc.ImportCandidates(ctx, cli)
	for name, callErr := range checks {
		if errcode.CodeOf(callErr) != errcode.PermissionDenied {
			t.Errorf("%s: code = %q, want permission_denied (%v)", name, errcode.CodeOf(callErr), callErr)
		}
	}
	if _, err := (&HostRuntime{}).SSHConfigService(); errcode.CodeOf(err) != errcode.Unavailable {
		t.Fatalf("missing service code = %q", errcode.CodeOf(err))
	}
}
