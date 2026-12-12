package app

import (
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secretstore"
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
	ctx := t.Context()
	// The record is internal: not listed, not on the topic snapshot, and not
	// readable through the path an agent answer takes.
	if metas, err := secrets.ListSecrets(ctx, testAppPrincipal, "", ""); err != nil || len(metas) != 0 {
		t.Fatalf("ListSecrets shows the internal record: %+v, %v", metas, err)
	}
	snap, err := hp.rt.secretService.store.Snapshot(ctx)
	if err != nil || len(snap.Secrets) != 0 {
		t.Fatalf("secret snapshot = %+v, %v", snap, err)
	}
	id := sshRecordID(t, hp, "ssh."+configID)
	if v, openErr := secrets.OpenSecretValue(ctx, id); openErr == nil || len(v) != 0 {
		t.Fatalf("public OpenSecretValue read an SSH record: %v", openErr)
	}
	port := sshSecretPort{svc: secrets}
	got, openErr := port.OpenSecret(ctx, id)
	if openErr != nil || string(got) != testSSHCanary {
		t.Fatalf("the SSH service cannot read its secret: %q, %v", got, openErr)
	}
	if got := hp.rt.transcripts.redactor.Redact("passphrase " + testSSHCanary); strings.Contains(got, testSSHCanary) {
		t.Fatalf("redactor did not learn the SSH secret: %q", got)
	}
}

func sshRecordID(t *testing.T, hp *HostProcess, name string) string {
	t.Helper()
	metas, err := hp.rt.secretService.store.ListOwnedSecrets(t.Context(), secretstore.OwnerSSH)
	if err != nil {
		t.Fatal(err)
	}
	for i := range metas {
		if metas[i].Name == name {
			return metas[i].SecretID
		}
	}
	t.Fatalf("no sshconn record %q in %+v", name, metas)
	return ""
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

// FUG-298: an SSH password can never reach an agent. The secret question
// refuses its id, and a user or agent cannot save an answer under an internal
// name to forge one.
func TestSecretQuestionRefusesAnInternalRecordAndReservedSaveName(t *testing.T) {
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
	saved, err := svc.Save(ctx, testAppPrincipal, &SSHSaveInput{Config: sshTestConfig("bastion"), Secret: redact.NewSecret(testSSHCanary)})
	if err != nil {
		t.Fatal(err)
	}
	internalID := sshRecordID(t, hp, "ssh."+saved.ID)

	opID, err := interaction.VendorOperationKey("sess-1", "turn-int", "vr-int")
	if err != nil {
		t.Fatal(err)
	}
	ticket, err := hp.rt.interactions.Ensure(&interaction.Spec{
		OperationID: opID, Kind: interaction.KindQuestion, Relayed: true, Summary: "Secret prompt",
		Questions: []interaction.Question{{ID: "q1", Question: "Token?", Secret: true}},
		Binding:   interaction.Binding{SessionID: "sess-1", TurnID: "turn-int", VendorRequestID: "vr-int"},
	})
	if err != nil {
		t.Fatal(err)
	}
	answer := func(commandID string, a InteractionAnswer) error {
		_, answerErr := hp.rt.AnswerInteraction(ctx, &AnswerInteractionCommand{
			CommandID: commandID, Principal: testAppPrincipal, Incarnation: hp.rt.interactions.Incarnation(),
			RequestID: ticket.RequestID, Outcome: OutcomeAnswered, Answers: []InteractionAnswer{a},
		})
		return answerErr
	}
	if got := errcode.CodeOf(answer("c-id", InteractionAnswer{QuestionID: "q1", SecretID: internalID})); got != errcode.StoreRecordNotFound {
		t.Fatalf("answer with an internal secret_id code = %v, want not found", got)
	}
	forged := InteractionAnswer{QuestionID: "q1", SecretValue: []byte("attacker-chosen-value"), SaveSecretName: "ssh." + saved.ID}
	if got := errcode.CodeOf(answer("c-name", forged)); got != errcode.SecretsInvalidName {
		t.Fatalf("answer saving under an internal name code = %v, want secrets_invalid_name", got)
	}
	secrets, secErr := hp.rt.SecretService()
	if secErr != nil {
		t.Fatal(secErr)
	}
	_, putErr := secrets.PutSecret(ctx, &PutSecretCommand{
		Principal: testAppPrincipal, CommandID: "c-put", ScopeKind: SecretScopeGlobal,
		Name: "ssh.x", Value: []byte("attacker-chosen-value"),
	})
	if errcode.CodeOf(putErr) != errcode.SecretsInvalidName {
		t.Fatalf("PutSecret named ssh.x code = %v, want secrets_invalid_name", errcode.CodeOf(putErr))
	}
	if _, delErr := secrets.DeleteSecret(ctx, &DeleteSecretCommand{Principal: testAppPrincipal, CommandID: "c-del", SecretID: internalID}); errcode.CodeOf(delErr) != errcode.StoreRecordNotFound {
		t.Fatalf("DeleteSecret of an internal record code = %v, want not found", errcode.CodeOf(delErr))
	}
	if v, openErr := (sshSecretPort{svc: secrets}).OpenSecret(ctx, internalID); openErr != nil || string(v) != testSSHCanary {
		t.Fatalf("the SSH secret did not survive: %q, %v", v, openErr)
	}
}
