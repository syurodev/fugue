package main

import (
	"context"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	sshv1 "github.com/syurodev/fugue/pkg/pb/fugue/ssh/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/ssh/v1/sshv1connect"
)

// SshConfigService (FUG-671): who is refused and with what, what the importer reads from a home of the test, and the rows of
// one data directory written and read by both hosts.

func sshCases() []contractCase {
	return []contractCase{
		{name: "ssh configurations are refused alike", seed: seedKeyring, run: runSSHRefusals},
		{name: "ssh hosts are imported alike", run: runSSHImport},
	}
}

// sshNoID names no configuration.
const sshNoID = "no-such-id"

// sshDraft is a valid configuration that a case changes to what it wants refused.
func sshDraft(change func(*sshv1.SshConfig)) *sshv1.SaveRequest {
	config := &sshv1.SshConfig{
		Name: "db", Host: "host.test", User: "deploy", Auth: sshv1.SshAuth_SSH_AUTH_PASSWORD,
		SaveMode: sshv1.SshSaveMode_SSH_SAVE_MODE_NEVER, ScopeKind: sshv1.SshScopeKind_SSH_SCOPE_KIND_GLOBAL,
	}
	if change != nil {
		change(config)
	}
	return &sshv1.SaveRequest{Config: config}
}

func sshRefusedSaves() map[string]*sshv1.SaveRequest {
	type c = sshv1.SshConfig
	return map[string]*sshv1.SaveRequest{
		"no config":         {},
		"no name":           sshDraft(func(s *c) { s.Name = "" }),
		"long name":         sshDraft(func(s *c) { s.Name = strings.Repeat("n", 101) }),
		"hidden name":       sshDraft(func(s *c) { s.Name = "a\u202eb" }),
		"spaced name":       sshDraft(func(s *c) { s.Name = "a " }),
		"no host":           sshDraft(func(s *c) { s.Host = "" }),
		"option host":       sshDraft(func(s *c) { s.Host = "-oProxyCommand=x" }),
		"shell host":        sshDraft(func(s *c) { s.Host = "$(id)" }),
		"half an address":   sshDraft(func(s *c) { s.Host = "a:b" }),
		"zone address":      sshDraft(func(s *c) { s.Host = "fe80::1%lo" }),
		"no user":           sshDraft(func(s *c) { s.User = "" }),
		"option user":       sshDraft(func(s *c) { s.User = "-l" }),
		"spaced user":       sshDraft(func(s *c) { s.User = "a b" }),
		"port":              sshDraft(func(s *c) { s.Port = 65536 }),
		"no scope":          sshDraft(func(s *c) { s.ScopeKind = 0 }),
		"unknown scope":     sshDraft(func(s *c) { s.ScopeKind = 9 }),
		"global workspace":  sshDraft(func(s *c) { s.WorkspaceId = "w" }),
		"no workspace":      sshDraft(func(s *c) { s.ScopeKind = sshv1.SshScopeKind_SSH_SCOPE_KIND_WORKSPACE }),
		"no auth":           sshDraft(func(s *c) { s.Auth = 0 }),
		"unknown auth":      sshDraft(func(s *c) { s.Auth = 9 }),
		"no save mode":      sshDraft(func(s *c) { s.SaveMode = 0 }),
		"no key path":       sshDraft(func(s *c) { s.Auth = sshv1.SshAuth_SSH_AUTH_KEY_FILE }),
		"relative key path": sshDraft(func(s *c) { s.Auth, s.KeyPath = sshv1.SshAuth_SSH_AUTH_KEY_FILE, "id" }),
		"unknown id":        sshDraft(func(s *c) { s.Id = sshNoID }),
		"unknown jump":      sshDraft(func(s *c) { s.ProxyJumpId = sshNoID }),
		"long secret":       {Config: sshDraft(nil).Config, Secret: make([]byte, 4097)},
		"two secrets":       {Config: sshDraft(nil).Config, Secret: []byte("s"), ClearSecret: true},
		"agent secret": {
			Config: sshDraft(func(s *c) { s.Auth = sshv1.SshAuth_SSH_AUTH_AGENT }).Config, Secret: []byte("s"),
		},
	}
}

// sshRefusals makes every call that has to be refused or has nothing to do.
func sshRefusals(h *contractHost, client sshv1connect.SshConfigServiceClient, when string) {
	contractCall(h, when+"list", client.List, &sshv1.ListRequest{WorkspaceId: "w"})
	for _, name := range slices.Sorted(maps.Keys(sshRefusedSaves())) {
		contractCall(h, when+"save "+name, client.Save, sshRefusedSaves()[name])
	}
	contractCall(h, when+"get", client.Get, &sshv1.GetRequest{Id: sshNoID})
	contractCall(h, when+"delete", client.Delete, &sshv1.DeleteRequest{Id: sshNoID, Confirm: true})
	contractCall(h, when+"duplicate", client.Duplicate, &sshv1.DuplicateRequest{Id: sshNoID})
	contractCall(h, when+"duplicate to a bad name", client.Duplicate, &sshv1.DuplicateRequest{Id: sshNoID, Name: " x"})
	contractCall(h, when+"provide", client.ProvideSecret, &sshv1.ProvideSecretRequest{Id: sshNoID, Secret: []byte("s")})
	contractCall(h, when+"provide nothing", client.ProvideSecret, &sshv1.ProvideSecretRequest{Id: sshNoID})
	contractCall(h, when+"trust no fingerprint", client.TrustHostKey, &sshv1.TrustHostKeyRequest{Id: sshNoID})
	trust := &sshv1.TrustHostKeyRequest{Id: sshNoID, Fingerprint: "SHA256:" + strings.Repeat("a", 43)}
	contractCall(h, when+"trust", client.TrustHostKey, trust)
	tested := contractOpen(h, client.Test, &sshv1.TestRequest{Id: sshNoID})
	h.record(when+"test", tested.next())
	tested.cancel()
}

func runSSHRefusals(h *contractHost) {
	unannounced := sshv1connect.NewSshConfigServiceClient(h.connect().hc, probeBaseURL)
	contractCall(h, "before hello", unannounced.List, &sshv1.ListRequest{})
	for _, kind := range []hostv1.ClientKind{hostv1.ClientKind_CLIENT_KIND_CLI, hostv1.ClientKind_CLIENT_KIND_APP_BACKGROUND} {
		other := sshv1connect.NewSshConfigServiceClient(h.join(kind).hc, probeBaseURL)
		contractCall(h, kind.String()+" list", other.List, &sshv1.ListRequest{})
		contractCall(h, kind.String()+" save", other.Save, sshDraft(nil))
		contractCall(h, kind.String()+" import", other.ImportCandidates, &sshv1.ImportCandidatesRequest{})
		contractCall(h, kind.String()+" trust", other.TrustHostKey, &sshv1.TrustHostKeyRequest{Id: sshNoID})
		tested := contractOpen(h, other.Test, &sshv1.TestRequest{Id: sshNoID})
		h.record(kind.String()+" test", tested.next())
		tested.cancel()
	}
	conn, vaultClient := h.vaultClient()
	client := sshv1connect.NewSshConfigServiceClient(conn.hc, probeBaseURL)
	sshRefusals(h, client, "locked ")
	contractCall(h, "unlock", vaultClient.Unlock, unlockWith(cheapvault.MasterPassword))
	sshRefusals(h, client, "unlocked ")
	stream := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: "ssh"})
	h.record(stepFirst, stream.next())
	stream.cancel()
}

// sshHomeFiles is a ~/.ssh with every kind of line the importer treats apart.
// Identity files are absolute, so that both homes read alike.
func sshHomeFiles() map[string]string {
	return map[string]string{
		"config": "# c\nProxyCommand touch ran\nHost prod other *.wild !no\n  HostName=host.test\n  Port +2222\n" +
			"  port 3\n  User deploy\n  IdentityFile \"/keys/%u id\"\n  ProxyJump me@bastion:22,second\n" +
			"Match exec \"true\"\n  HostName evil.test\nHost -x\nHost a\n HostName -oProxyCommand=x\nHost b\n Port 70000\n" +
			"Host c\n User -l\nHost d\n IdentityFile rel\n ProxyJump -J\nHost e\u202e\nHost f\xff\n HostName f.test\n" +
			"Include conf.d/*\nInclude ../x /etc/passwd\nInclude self\nInclude gone out\nInclude a/b/c/d/e/f/g/h/i\n" +
			"Include [\nHost \"q u\"\n  HostName q.test\r\n",
		"conf.d/b": "Host second\n",
		"conf.d/a": "Host first\nInclude deep1\n",
		"deep1":    "Include deep2\n",
		"deep2":    "Include deep3\nHost deep\n",
		"deep3":    "Host too-deep\n",
	}
}

func runSSHImport(h *contractHost) {
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	client := sshv1connect.NewSshConfigServiceClient(conn.hc, probeBaseURL)
	importCandidates := func(step string) {
		res, err := client.ImportCandidates(h.context(), connect.NewRequest(&sshv1.ImportCandidatesRequest{}))
		h.bounded()
		if err != nil {
			h.record(step, refusal(h.t, err))
			return
		}
		res.Msg.Issues = slices.DeleteFunc(res.Msg.GetIssues(), sshSaidByRustOnly)
		h.record(step, answer(h.t, res.Msg))
	}
	importCandidates("no ssh directory")
	dir := filepath.Join(sshHome(h), ".ssh")
	for name, text := range sshHomeFiles() {
		path := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			h.t.Fatalf("make a directory: %v", err)
		}
		if err := os.WriteFile(path, []byte(text), 0o600); err != nil {
			h.t.Fatalf("write the config: %v", err)
		}
	}
	for name, target := range map[string]string{"self": "config", "out": "/nonexistent"} {
		if err := os.Symlink(target, filepath.Join(dir, name)); err != nil {
			h.t.Fatalf("link: %v", err)
		}
	}
	importCandidates("a full config")
	if err := os.WriteFile(filepath.Join(dir, "config"), []byte("Host a\n# "+strings.Repeat("x", 4096)), 0o600); err != nil {
		h.t.Fatalf("write the config: %v", err)
	}
	importCandidates("a long line")
}

// sshSaidByRustOnly is an issue with a reason only the Rust host gives
// (docs/ports.md); its own tests check them.
func sshSaidByRustOnly(issue *sshv1.SshImportIssue) bool {
	return slices.Contains([]string{"match_skipped", "proxy_command_skipped", "proxy_jump_hops_skipped"}, issue.GetReason())
}

// sshHome is the HOME the host of h started with.
func sshHome(h *contractHost) string {
	for _, entry := range h.scratch.env {
		if home, ok := strings.CutPrefix(entry, "HOME="); ok {
			return home
		}
	}
	h.t.Fatal("the host has no HOME")
	return ""
}

// sshHost is one run of a host of kind over the data directory of s, unlocked.
type sshHost struct {
	h      *contractHost
	hc     connect.HTTPClient
	client sshv1connect.SshConfigServiceClient
	events *contractStream
}

func startSSHHost(t *testing.T, kind string, s scratch) sshHost {
	t.Helper()
	h := &contractHost{
		t: t, kind: kind, proc: spawnHost(t, kind, s), dataDir: s.dataDir, scratch: s,
		context: func() context.Context { return t.Context() },
	}
	h.socket = awaitServing(t, h.proc, h.dataDir).SocketPath
	conn, vaultClient := h.vaultClient()
	sshCall(t, vaultClient.Unlock, unlockWith(cheapvault.MasterPassword))
	events := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: "ssh"})
	events.next()
	client := sshv1connect.NewSshConfigServiceClient(conn.hc, probeBaseURL)
	return sshHost{h: h, hc: conn.hc, client: client, events: events}
}

func (s sshHost) stop() {
	s.events.cancel()
	s.h.stop()
}

// event is the type and payload of the next event of the ssh topic.
func (s sshHost) event(t *testing.T) (string, string) {
	t.Helper()
	item := <-s.events.items
	message, ok := item.message.(*hostv1.SubscribeResponse)
	if !ok {
		t.Fatalf("the ssh stream gave %v", item.err)
	}
	return message.GetEvent().GetType(), string(message.GetEvent().GetPayload())
}

func sshCall[Req, Res any](
	t *testing.T, call func(context.Context, *connect.Request[Req]) (*connect.Response[Res], error), msg *Req,
) *Res {
	t.Helper()
	res, err := call(t.Context(), connect.NewRequest(msg))
	if err != nil {
		t.Fatalf("%T: %v", msg, err)
	}
	return res.Msg
}

func sameMessage(t *testing.T, what string, want, got proto.Message) {
	t.Helper()
	if !proto.Equal(want, got) {
		t.Fatalf("%s:\nwant %s\ngot  %s", what, protojson.Format(want), protojson.Format(got))
	}
}
