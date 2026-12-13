package app

import (
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/database"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secretstore"
)

const testDBCanary = "db-canary-password-135790"

func dbTestConnection(name string) DBConnection {
	return DBConnection{
		Name: name, Engine: database.EnginePostgres, Host: "db.example.internal", Port: 5432, Database: "app", User: "app_user",
		Auth: database.AuthUserPassword, SaveMode: database.SaveForever, EnvLabel: "dev", WarnBeforeProdWrites: true,
		Scope: DBScope{Kind: database.ScopeGlobal},
	}
}

// A FOREVER password goes through the secret service as an internal record of
// the database owner: it is not listed, the redactor learns it, and deleting the
// connection removes it.
func TestDatabaseServiceStoresThePasswordThroughTheSecretService(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	hp := startAppStateHost(t, cheapVaultDataDir(t), clk)
	closeAppStateHost(t, hp)
	ctx := t.Context()
	unlockCheapVault(t, hp)
	svc, err := hp.rt.DatabaseService()
	if err != nil {
		t.Fatal(err)
	}
	secrets, err := hp.rt.SecretService()
	if err != nil {
		t.Fatal(err)
	}
	saved, err := svc.Save(ctx, testAppPrincipal, &DBSaveInput{Config: dbTestConnection("shop"), Secrets: DBSecrets{Password: redact.NewSecret(testDBCanary)}})
	if err != nil || !saved.HasPassword {
		t.Fatalf("Save = %+v, %v", saved, err)
	}
	if metas, listErr := secrets.ListSecrets(ctx, testAppPrincipal, "", ""); listErr != nil || len(metas) != 0 {
		t.Fatalf("ListSecrets shows the internal record: %+v, %v", metas, listErr)
	}
	if got := hp.rt.transcripts.redactor.Redact("password " + testDBCanary); strings.Contains(got, testDBCanary) {
		t.Fatalf("the redactor did not learn the database password: %q", got)
	}
	assertDatabaseRecordIsOwnedAndRemoved(t, hp, svc, saved.ID)
}

// assertDatabaseRecordIsOwnedAndRemoved checks that the password record belongs
// to the database owner alone, and that deleting the connection removes it. The
// record's name is fixed, so writing it again returns its id.
func assertDatabaseRecordIsOwnedAndRemoved(t *testing.T, hp *HostProcess, svc *DatabaseService, connectionID string) {
	t.Helper()
	ctx := t.Context()
	store := hp.rt.secretService.store
	meta, err := store.PutOwnedSecret(ctx, secretstore.OwnerDatabase, "global", "", "database."+connectionID+".password", databaseRecordNote, []byte(testDBCanary))
	if err != nil {
		t.Fatalf("the password record is not where the service put it: %v", err)
	}
	if _, readErr := store.OpenOwnedSecretValue(ctx, secretstore.OwnerSSH, meta.SecretID); readErr == nil {
		t.Fatal("another owner read the database password")
	}
	if delErr := svc.Delete(ctx, testAppPrincipal, connectionID, ""); delErr != nil {
		t.Fatal(delErr)
	}
	if _, readErr := store.OpenOwnedSecretValue(ctx, secretstore.OwnerDatabase, meta.SecretID); errcode.CodeOf(readErr) != errcode.StoreRecordNotFound {
		t.Fatalf("the password record outlived the connection: %v", readErr)
	}
}

func TestDatabaseServiceRequiresAppPrincipal(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	hp := startAppStateHost(t, cheapVaultDataDir(t), clk)
	closeAppStateHost(t, hp)
	ctx := t.Context()
	unlockCheapVault(t, hp)
	svc, err := hp.rt.DatabaseService()
	if err != nil {
		t.Fatal(err)
	}
	cli := string(KindCLI)
	checks := map[string]error{}
	_, checks["List"] = svc.List(ctx, cli, "")
	_, checks["Get"] = svc.Get(ctx, cli, "x", "")
	_, checks["Save"] = svc.Save(ctx, cli, &DBSaveInput{Config: dbTestConnection("a")})
	checks["Delete"] = svc.Delete(ctx, cli, "x", "")
	_, checks["Duplicate"] = svc.Duplicate(ctx, cli, "x", "", "")
	_, checks["ParseURL"] = svc.ParseURL(cli, "postgres://u@h/db")
	_, checks["Test"] = svc.Test(ctx, cli, &DBTestInput{Config: dbTestConnection("a")}, nil)
	_, checks["ListDatabases"] = svc.ListDatabases(ctx, cli, "x", "")
	checks["ProvidePassword"] = svc.ProvidePassword(ctx, cli, "x", "", DBSecrets{Password: redact.NewSecret("s")})
	for name, callErr := range checks {
		if errcode.CodeOf(callErr) != errcode.PermissionDenied {
			t.Errorf("%s as a cli client = %v, want permission_denied", name, callErr)
		}
	}
}

// RegisterExportGrant is the one call that turns a path into a file the host
// writes: the app-layer principal check alone must refuse every other client.
func TestDatabaseServiceRefusesExportGrantsToNonAppPrincipals(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	hp := startAppStateHost(t, cheapVaultDataDir(t), clk)
	closeAppStateHost(t, hp)
	unlockCheapVault(t, hp)
	svc, err := hp.rt.DatabaseService()
	if err != nil {
		t.Fatal(err)
	}
	for _, kind := range []ClientKind{KindCLI, KindTUI, KindAppBackground} {
		_, callErr := svc.RegisterExportGrant(t.Context(), string(kind), &DBExportGrantInput{SessionID: "s", WorkspaceID: "w", Owner: "conn-1", Path: "/tmp/fixture.csv"})
		if errcode.CodeOf(callErr) != errcode.PermissionDenied {
			t.Errorf("RegisterExportGrant as %s = %v, want permission_denied", kind, callErr)
		}
	}
}

// The SSH service asks the database service who tunnels through a
// configuration, so deleting a used configuration is confirmed first.
func TestDatabaseConnectionsAreUsersOfTheirSSHConfiguration(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	hp := startAppStateHost(t, cheapVaultDataDir(t), clk)
	closeAppStateHost(t, hp)
	ctx := t.Context()
	unlockCheapVault(t, hp)
	db, err := hp.rt.DatabaseService()
	if err != nil {
		t.Fatal(err)
	}
	ssh, err := hp.rt.SSHConfigService()
	if err != nil {
		t.Fatal(err)
	}
	cfg, err := ssh.Save(ctx, testAppPrincipal, &SSHSaveInput{Config: sshTestConfig("bastion")})
	if err != nil {
		t.Fatal(err)
	}
	conn := dbTestConnection("behind")
	conn.SSHConfigID = cfg.ID
	saved, err := db.Save(ctx, testAppPrincipal, &DBSaveInput{Config: conn})
	if err != nil {
		t.Fatal(err)
	}
	res, err := ssh.Delete(ctx, testAppPrincipal, cfg.ID, "", false)
	if err != nil || res.Deleted || len(res.Users) != 1 || res.Users[0].Kind != database.UserKindDatabase || res.Users[0].ID != saved.ID {
		t.Fatalf("Delete without confirm = %+v, %v", res, err)
	}
	// A Global connection cannot use a Workspace SSH configuration.
	wsCfg := sshTestConfig("ws bastion")
	wsCfg.Scope = SSHScope{Kind: "workspace", WorkspaceID: testWorkspaceID}
	ws, err := ssh.Save(ctx, testAppPrincipal, &SSHSaveInput{Config: wsCfg})
	if err != nil {
		t.Fatal(err)
	}
	global := dbTestConnection("global behind ws")
	global.SSHConfigID = ws.ID
	_, err = db.Save(ctx, testAppPrincipal, &DBSaveInput{Config: global})
	if errcode.CodeOf(err) != errcode.DatabaseInvalidConnection {
		t.Fatalf("a Global connection on a Workspace SSH configuration = %v", err)
	}
}

func TestDatabaseServiceParseURLKeepsThePasswordOnTheHost(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	hp := startAppStateHost(t, cheapVaultDataDir(t), clk)
	closeAppStateHost(t, hp)
	unlockCheapVault(t, hp)
	svc, err := hp.rt.DatabaseService()
	if err != nil {
		t.Fatal(err)
	}
	parsed, err := svc.ParseURL(testAppPrincipal, "postgres://alice:"+testDBCanary+"@db.example.internal/shop")
	if err != nil || !parsed.PasswordPresent || parsed.PendingID == "" {
		t.Fatalf("ParseURL = %+v, %v", parsed, err)
	}
	_, err = svc.ParseURL(testAppPrincipal, "postgres://alice:"+testDBCanary+"@host:badport/shop")
	if errcode.CodeOf(err) != errcode.DatabaseInvalidURL || strings.Contains(err.Error(), testDBCanary) {
		t.Fatalf("a bad URL = %v", err)
	}
}
