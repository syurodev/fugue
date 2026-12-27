package main

import (
	"testing"

	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/secretstore"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/database/v1/databasev1connect"
	sshv1 "github.com/syurodev/fugue/pkg/pb/fugue/ssh/v1"
)

// The rows, sealed records and secrets of one data directory, written and read
// in turn by the two hosts (FUG-671).

const (
	sshShared = "w"
	goTyped   = "typed-on-go-9f2c"
	rustTyped = "typed-on-rust-41be"
)

// sshSeeded is what the Go host saved.
type sshSeeded struct {
	bastion, target, private, never *sshv1.SshConfig
}

func TestRustAndGoShareSSHConfigurations(t *testing.T) {
	t.Parallel()
	coreBinary(t, "fugue-hostd")
	s := newScratch(t, probeGoHost, "")
	seedKeyring(t, s.dataDir)

	first := startSSHHost(t, probeGoHost, s)
	seeded := seedSSH(t, first)
	// A save answers with the time it was made at, a read with what was stored.
	for _, c := range []**sshv1.SshConfig{&seeded.bastion, &seeded.target, &seeded.private, &seeded.never} {
		*c = sshCall(t, first.client.Get, &sshv1.GetRequest{Id: (*c).GetId(), WorkspaceId: sshShared}).GetConfig()
	}
	listed := sshList(t, first)
	addSSHDatabaseUser(t, first, seeded.bastion.GetId())
	first.stop()

	second := startSSHHost(t, probeRustHost, s)
	sameMessage(t, "the list of the Rust host", listed, sshList(t, second))
	kept := changeSSH(t, second, &seeded)
	afterRust := sshList(t, second)
	second.stop()
	checkSSHSecret(t, s.dataDir, rustTyped)

	third := startSSHHost(t, probeGoHost, s)
	sameMessage(t, "the list of the Go host", afterRust, sshList(t, third))
	sameMessage(t, "the users the Go host finds", kept, sshDelete(t, third, seeded.bastion.GetId(), false))
	third.stop()

	fourth := startSSHHost(t, probeRustHost, s)
	removed := sshDelete(t, fourth, seeded.bastion.GetId(), true)
	if !removed.GetDeleted() || len(removed.GetUsers()) != len(kept.GetUsers()) {
		t.Fatalf("the Rust delete answered %v", removed)
	}
	sshWant(t, fourth, "config_deleted", seeded.bastion.GetId(), sshShared)
	// The configuration made on Rust went through the bastion with a password,
	// which the Rust host drops with the jump.
	if kind, _ := fourth.event(t); kind != "config_saved" {
		t.Fatalf("after the delete the Rust host published %s", kind)
	}
	left := sshList(t, fourth)
	fourth.stop()

	last := startSSHHost(t, probeGoHost, s)
	defer last.stop()
	// Go opens every row the Rust delete sealed again, and finds no jump left.
	sameMessage(t, "the list after the delete", left, sshList(t, last))
	for _, c := range sshList(t, last).GetConfigs() {
		if c.GetProxyJumpId() != "" || c.GetId() == seeded.bastion.GetId() {
			t.Fatalf("after the delete: %v", c)
		}
	}
}

// sshWant takes the next event of the ssh topic and checks it byte for byte.
func sshWant(t *testing.T, host sshHost, kind, id, workspace string) {
	t.Helper()
	want := `{"config_id":"` + id + `"}`
	if workspace != "" {
		want = `{"config_id":"` + id + `","workspace_id":"` + workspace + `"}`
	}
	if gotKind, got := host.event(t); gotKind != kind || got != want {
		t.Fatalf("the %s host published %s %s, want %s %s", host.h.kind, gotKind, got, kind, want)
	}
}

func sshSave(t *testing.T, host sshHost, req *sshv1.SaveRequest) *sshv1.SshConfig {
	t.Helper()
	saved := sshCall(t, host.client.Save, req).GetConfig()
	sshWant(t, host, "config_saved", saved.GetId(), saved.GetWorkspaceId())
	return saved
}

func sshList(t *testing.T, host sshHost) *sshv1.ListResponse {
	t.Helper()
	return sshCall(t, host.client.List, &sshv1.ListRequest{WorkspaceId: sshShared})
}

func sshDelete(t *testing.T, host sshHost, id string, confirm bool) *sshv1.DeleteResponse {
	t.Helper()
	req := &sshv1.DeleteRequest{Id: id, WorkspaceId: sshShared, Confirm: confirm}
	return sshCall(t, host.client.Delete, req)
}

func seedSSH(t *testing.T, host sshHost) sshSeeded {
	t.Helper()
	var out sshSeeded
	req := sshDraft(func(c *sshv1.SshConfig) {
		c.Name, c.SaveMode = "bastion <&>", sshv1.SshSaveMode_SSH_SAVE_MODE_FOREVER
	})
	req.Secret = []byte(goTyped)
	out.bastion = sshSave(t, host, req)
	out.target = sshSave(t, host, sshDraft(func(c *sshv1.SshConfig) {
		c.Name, c.ProxyJumpId = "target", out.bastion.GetId()
		c.Auth, c.KeyPath = sshv1.SshAuth_SSH_AUTH_KEY_FILE, "~/.ssh/id"
		c.Host, c.Port = "::1", 2222
	}))
	out.private = sshSave(t, host, sshDraft(func(c *sshv1.SshConfig) {
		c.Name, c.ProxyJumpId = "private", out.bastion.GetId()
		c.ScopeKind, c.WorkspaceId = sshv1.SshScopeKind_SSH_SCOPE_KIND_WORKSPACE, sshShared
		c.Auth = sshv1.SshAuth_SSH_AUTH_AGENT
	}))
	out.never = sshSave(t, host, sshDraft(func(c *sshv1.SshConfig) { c.Name = "never" }))
	return out
}

// changeSSH reads and writes on the Rust host what the Go host saved. It gives
// the users of the jump.
func changeSSH(t *testing.T, host sshHost, seeded *sshSeeded) *sshv1.DeleteResponse {
	t.Helper()
	for _, want := range []*sshv1.SshConfig{seeded.bastion, seeded.target, seeded.private, seeded.never} {
		got := sshCall(t, host.client.Get, &sshv1.GetRequest{Id: want.GetId(), WorkspaceId: sshShared}).GetConfig()
		sameMessage(t, "get "+want.GetName(), want, got)
	}

	// An edit that leaves what the secret is for keeps the stored secret and when the configuration was made.
	edit, ok := proto.Clone(seeded.bastion).(*sshv1.SshConfig)
	if !ok {
		t.Fatal("clone")
	}
	edit.Name = "bastion <&> edited"
	edited := sshSave(t, host, &sshv1.SaveRequest{Config: edit})
	if !edited.GetHasSecret() || !proto.Equal(edited.GetCreatedAt(), seeded.bastion.GetCreatedAt()) {
		t.Fatalf("the Rust edit answered %v", edited)
	}

	req := sshDraft(func(c *sshv1.SshConfig) {
		c.Name, c.ProxyJumpId = "made-on-rust", seeded.bastion.GetId()
		c.SaveMode = sshv1.SshSaveMode_SSH_SAVE_MODE_FOREVER
	})
	req.Secret = []byte(rustTyped)
	sshSave(t, host, req)

	copied := sshCall(t, host.client.Duplicate, &sshv1.DuplicateRequest{Id: seeded.bastion.GetId()}).GetConfig()
	if copied.GetName() != "bastion <&> edited (copy)" || copied.GetHasSecret() {
		t.Fatalf("the Rust copy is %v", copied)
	}
	sshWant(t, host, "config_duplicated", copied.GetId(), "")

	kept := sshDelete(t, host, seeded.bastion.GetId(), false)
	if kept.GetDeleted() || len(kept.GetUsers()) != 4 || kept.GetHiddenUsers() != 0 {
		t.Fatalf("the Rust host found %v", kept)
	}
	return kept
}

// addSSHDatabaseUser saves on the Go host a database connection that tunnels
// through id.
func addSSHDatabaseUser(t *testing.T, host sshHost, id string) {
	t.Helper()
	databases := databasev1connect.NewDatabaseServiceClient(host.hc, probeBaseURL)
	sshCall(t, databases.SaveConnection, &databasev1.SaveConnectionRequest{Connection: &databasev1.DbConnection{
		Name: "reports", Engine: databasev1.DbEngine_DB_ENGINE_POSTGRES, Host: "db.test", Port: 5432, User: "reader",
		Auth: databasev1.DbAuth_DB_AUTH_NONE, SaveMode: databasev1.DbSaveMode_DB_SAVE_MODE_NEVER, EnvLabel: "dev",
		ScopeKind: databasev1.DbScopeKind_DB_SCOPE_KIND_GLOBAL, SshConfigId: id,
	}})
}

// checkSSHSecret opens with the Go store what the Rust host stored.
func checkSSHSecret(t *testing.T, dataDir, want string) {
	t.Helper()
	store := openGoStore(t, dataDir)
	defer closeGoStore(t, store)
	secrets := secretstore.New(store.DB(), unlockedGo(t, store), secretsClock(), ids.NewSequence("ssh-check-"))
	known, err := secrets.KnownValues(t.Context())
	if err != nil {
		t.Fatalf("Go did not open the secrets: %v", err)
	}
	for _, k := range known {
		if k.Value.Reveal() == want {
			return
		}
	}
	t.Fatalf("Go holds %d secrets, none is the one the Rust host stored", len(known))
}
