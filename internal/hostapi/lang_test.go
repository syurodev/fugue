package hostapi

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"testing"
	"time"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/fakelsp"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	langv1 "github.com/syurodev/fugue/pkg/pb/fugue/lang/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/lang/v1/langv1connect"
	workspacev1 "github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1/workspacev1connect"
)

// hostWithLangServer is a host over a socket whose server table holds the fake
// language server.
func hostWithLangServer(t *testing.T, spec app.LangServerSpec) *Server {
	t.Helper()
	dir := shortDir(t)
	clk := clock.NewFake(time.Unix(0, 0))
	sock, err := ListenSocket(t.Context(), SocketOptions{DataDir: dir})
	if err != nil {
		t.Fatal(err)
	}
	srv := NewServer(ServerConfig{Socket: sock, DataDir: dir, IDs: ids.NewUUIDv7(clk, ids.NewDeterministic("conn")), HostUID: int64(os.Getuid())})
	hp, err := app.StartHost(t.Context(), &app.HostDeps{
		DataDir:      dir,
		WorkspaceEnv: config.MapEnv{config.EnvFugueHome: filepath.Join(t.TempDir(), "Fugue")},
		Config:       app.HostConfig{HostVersion: testHostE2EVersion, APIVersions: []string{"v1"}},
		Clock:        clk, IDs: ids.NewUUIDv7(clk, ids.NewDeterministic("host")), Transport: srv,
		VendorHostEnv:        os.Environ(),
		TestLangProcessClock: testutil.OSClock(),
		TestLanguageServers:  []app.LangServerSpec{spec},
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := srv.Start(t.Context(), hp.Runtime()); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if err := srv.Drain(context.WithoutCancel(t.Context()), true); err != nil {
			t.Errorf("cleanup drain: %v", err)
		}
		if err := hp.Close(); err != nil {
			t.Errorf("close host: %v", err)
		}
	})
	return srv
}

func connectCodeOf(err error) connect.Code {
	if err == nil {
		return 0
	}
	return connect.CodeOf(err)
}

// langWire is an app client, a workspace with one root and the result file the
// fake server answers from.
type langWire struct {
	srv   *Server
	langs langv1connect.LangServiceClient
	wsID  string
	root  string
}

func newLangWire(t *testing.T) *langWire {
	t.Helper()
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	result := filepath.Join(t.TempDir(), "result.json")
	return newLangWireFor(t, app.LangServerSpec{Language: "go", Command: exe, Args: fakelsp.Args(fakelsp.Normal, result), Files: map[string]string{".go": "go"}}, result)
}

// newLangWireFor is newLangWire over a host whose only language server is spec.
func newLangWireFor(t *testing.T, spec app.LangServerSpec, result string) *langWire {
	t.Helper()
	srv := hostWithLangServer(t, spec)
	host, httpClient := newTestClient(t, srv.cfg.Socket.Path)
	workspaces := workspacev1connect.NewWorkspaceServiceClient(httpClient, "http://fugue")
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatal(err)
	}
	created, err := workspaces.CreateWorkspace(t.Context(), connect.NewRequest(&workspacev1.CreateWorkspaceRequest{Name: "lang-wire"}))
	if err != nil {
		t.Fatal(err)
	}
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{langWireMain, "util.go"} {
		if writeErr := os.WriteFile(filepath.Join(root, name), []byte("package main\n"), 0o600); writeErr != nil {
			t.Fatal(writeErr)
		}
	}
	answer := `[{"uri":"file://` + filepath.Join(root, "util.go") + `","range":{"start":{"line":3,"character":5}}}]`
	if writeErr := os.WriteFile(result, []byte(answer), 0o600); writeErr != nil {
		t.Fatal(writeErr)
	}
	ws := created.Msg.Workspace
	if _, addErr := workspaces.AddRoot(t.Context(), connect.NewRequest(&workspacev1.AddRootRequest{Id: ws.Id, Name: workspaceTestMainRoot, Path: root, Access: "rw", ExpectedHash: ws.ConfigHash})); addErr != nil {
		t.Fatal(addErr)
	}
	return &langWire{srv: srv, langs: langv1connect.NewLangServiceClient(httpClient, "http://fugue"), wsID: ws.Id, root: root}
}

func (w *langWire) definition(t *testing.T, langs langv1connect.LangServiceClient) (*connect.Response[langv1.GoToDefinitionResponse], error) {
	t.Helper()
	resp, err := langs.GoToDefinition(t.Context(), connect.NewRequest(&langv1.GoToDefinitionRequest{WorkspaceId: w.wsID, RootName: workspaceTestMainRoot, Path: langWireMain, Line: 1}))
	if err != nil {
		return nil, fmt.Errorf("go to definition: %w", err)
	}
	return resp, nil
}

func (w *langWire) assertListed(t *testing.T) {
	t.Helper()
	listed, err := w.langs.ListLanguageServers(t.Context(), connect.NewRequest(&langv1.ListLanguageServersRequest{WorkspaceId: w.wsID}))
	if err != nil || len(listed.Msg.Servers) != 1 || listed.Msg.Servers[0].Consent != "ask" || !listed.Msg.Servers[0].Installed {
		t.Fatalf("list = (%v, %v)", listed, err)
	}
}

// allow sends the consent with its command id, after checking that a request
// without one is refused.
func (w *langWire) allow(t *testing.T) {
	t.Helper()
	noID := connect.NewRequest(&langv1.SetLanguageConsentRequest{WorkspaceId: w.wsID, Allowed: true})
	if _, err := w.langs.SetLanguageConsent(t.Context(), noID); connectCodeOf(err) != connect.CodeInvalidArgument {
		t.Fatalf("consent without a command id: %v, want invalid_argument", err)
	}
	allow := connect.NewRequest(&langv1.SetLanguageConsentRequest{CommandId: "c1", WorkspaceId: w.wsID, Allowed: true})
	if _, err := w.langs.SetLanguageConsent(t.Context(), allow); err != nil {
		t.Fatal(err)
	}
}

const langWireMain = "main.go"

// TestLangServiceOverTheWire pins the wire half of FUG-268: the app client
// kind is served, the consent gate answers with its typed code, and a
// definition comes back with its position.
func TestLangServiceOverTheWire(t *testing.T) {
	t.Parallel()
	w := newLangWire(t)
	if _, err := w.definition(t, w.langs); connectCodeOf(err) != connect.CodeFailedPrecondition {
		t.Fatalf("definition without consent: %v, want failed_precondition", err)
	}
	w.assertListed(t)
	w.allow(t)
	got, err := w.definition(t, w.langs)
	if err != nil || len(got.Msg.Locations) != 1 {
		t.Fatalf("definition = (%v, %v)", got, err)
	}
	if loc := got.Msg.Locations[0]; !loc.InsideRoot || loc.RootName != workspaceTestMainRoot || loc.Path != "util.go" || loc.Line != 3 || loc.Character != 5 {
		t.Fatalf("location = %v", loc)
	}
	sync := connect.NewRequest(&langv1.SyncDocumentRequest{WorkspaceId: w.wsID, RootName: workspaceTestMainRoot, Path: langWireMain, Version: 1, Content: "package main\n"})
	if _, err = w.langs.SyncDocument(t.Context(), sync); err != nil {
		t.Fatal(err)
	}
}

// TestLangServiceRefusesEveryOtherClientKind pins that a CLI client gets
// permission_denied from every RPC of the service.
func TestLangServiceRefusesEveryOtherClientKind(t *testing.T) {
	t.Parallel()
	w := newLangWire(t)
	cliHost, cliHTTP := newTestClient(t, w.srv.cfg.Socket.Path)
	if _, err := cliHost.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
		t.Fatal(err)
	}
	cli := langv1connect.NewLangServiceClient(cliHTTP, "http://fugue")
	ctx := t.Context()
	_, listErr := cli.ListLanguageServers(ctx, connect.NewRequest(&langv1.ListLanguageServersRequest{WorkspaceId: w.wsID}))
	_, setErr := cli.SetLanguageConsent(ctx, connect.NewRequest(&langv1.SetLanguageConsentRequest{CommandId: "c", WorkspaceId: w.wsID, Allowed: true}))
	_, syncErr := cli.SyncDocument(ctx, connect.NewRequest(&langv1.SyncDocumentRequest{WorkspaceId: w.wsID}))
	_, defErr := w.definition(t, cli)
	for name, err := range map[string]error{"list": listErr, "set consent": setErr, "sync": syncErr, "definition": defErr} {
		if connectCodeOf(err) != connect.CodePermissionDenied {
			t.Errorf("%s by a cli client: %v, want permission_denied", name, err)
		}
	}
}

// publicCodeOf is the host's public error code a client reads from the error detail.
func publicCodeOf(err error) string {
	var cerr *connect.Error
	if !errors.As(err, &cerr) {
		return ""
	}
	for _, d := range cerr.Details() {
		msg, valueErr := d.Value()
		if valueErr != nil {
			continue
		}
		if detail, ok := msg.(*hostv1.ErrorDetail); ok {
			return detail.GetCode()
		}
	}
	return ""
}

// TestLangServerMissingFromPathAnswersNoServerOverTheWire pins what the File tab
// reads when the server command is not installed (FUG-268 follow-up): the public
// code lang.no_server, which the app turns into "install <server>", before and
// after the consent, and an unknown workspace stays a typed error of its own.
func TestLangServerMissingFromPathAnswersNoServerOverTheWire(t *testing.T) {
	t.Parallel()
	spec := app.LangServerSpec{Language: "typescript", Command: "fugue-test-no-such-language-server", Args: []string{"--stdio"}, Files: map[string]string{".go": "typescript"}}
	w := newLangWireFor(t, spec, filepath.Join(t.TempDir(), "result.json"))
	for _, step := range []string{"before the consent", "after the consent"} {
		_, err := w.definition(t, w.langs)
		if got := publicCodeOf(err); got != "lang.no_server" {
			t.Fatalf("definition %s: %v has public code %q, want lang.no_server", step, err, got)
		}
		if step == "before the consent" {
			w.allow(t)
		}
	}
	listed, err := w.langs.ListLanguageServers(t.Context(), connect.NewRequest(&langv1.ListLanguageServersRequest{WorkspaceId: w.wsID}))
	if err != nil || len(listed.Msg.Servers) != 1 || listed.Msg.Servers[0].Installed || listed.Msg.Servers[0].Server != spec.Command {
		t.Fatalf("list = (%v, %v), want the server listed as not installed", listed, err)
	}
	if _, err := w.langs.ListLanguageServers(t.Context(), connect.NewRequest(&langv1.ListLanguageServersRequest{WorkspaceId: "no-such-workspace"})); publicCodeOf(err) != "workspace.not_found" {
		t.Fatalf("list of an unknown workspace: %v", err)
	}
}
