package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"connectrpc.com/connect"
	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/testutil"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	interactionv1 "github.com/syurodev/fugue/pkg/pb/fugue/interaction/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/interaction/v1/interactionv1connect"
	sessiontoolsv1 "github.com/syurodev/fugue/pkg/pb/fugue/sessiontools/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/sessiontools/v1/sessiontoolsv1connect"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// The session principal of fugue-hostd (FUG-657) with the real
// fugue-mcp-bridge: the scripted vendor attaches from inside its own session,
// through the bridge and by itself. Only the Rust host is asked: the Go host
// serves memory tools here and checks no peer on Attach.

const (
	contractSessionTools = "contract session tools"
	sessionToolsAnswer   = "contract-session-tools"
	sessionTokenAnswer   = "contract-session-token"
	// The version internal/hostapi drills the bridge with: built with another
	// one, this build would replace the binary that drill reads.
	sessionBridgeVersion = "FUGUE_BUILD_VERSION=0.0.0-drill"
)

func TestRustSessionPrincipal(t *testing.T) {
	t.Parallel()
	// fugue-hostd looks for it beside itself when it starts.
	testutil.BuildCore(t, filepath.Join("..", "..", "core"), "fugue-mcp-bridge", sessionBridgeVersion)
	runContractCase(t, probeRustHost, &contractCase{name: "the session principal", seed: seedVendor, run: runSessionPrincipal})
}

func runSessionPrincipal(h *contractHost) {
	conn, vendors := h.vendorClient()
	h.unlock(conn)
	started := contractCall(h, "start", vendors.StartSession, startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace))
	id := started.GetSession().GetSessionId()
	h.releaseInit(vendors)
	contractCall(h, "send", vendors.Send, &vendorsv1.SendRequest{CommandId: "tools-send", SessionId: id, Text: contractSessionTools})
	answers := filepath.Join(filepath.Dir(h.dataDir), sessionToolsAnswer)
	testutil.Poll(h.t, "the vendor to try its tools", func() bool {
		h.bounded()
		raw, err := os.ReadFile(filepath.Clean(answers))
		return err == nil && bytes.HasSuffix(raw, []byte("\n"))
	})
	want := []string{
		"argv holds the token: false",
		"bridge instructions: true",
		"bridge tools: 0",
		"bridge call: true the tool is not available to this session",
		"attach: ok",
		"list: ok 0",
		"instructions: true",
		"call: not_found",
		"vault: permission_denied: the session principal may not call this rpc",
		"pending: permission_denied: the session principal may not call this rpc",
		"hello on the session connection: permission_denied",
		"hello on a new connection: permission_denied",
	}
	if diff := cmp.Diff(want, strings.Split(h.vendorAnswer(sessionToolsAnswer), "\n")); diff != "" {
		h.t.Fatalf("the vendor saw (-want +got):\n%s", diff)
	}
	h.awaitState(vendors, "ready")

	// The test is no process of the session, though it holds the token.
	token := h.vendorAnswer(sessionTokenAnswer)
	outsider := sessiontoolsv1connect.NewSessionToolServiceClient(h.connect().hc, probeBaseURL)
	_, err := outsider.Attach(h.context(), connect.NewRequest(&sessiontoolsv1.AttachRequest{SessionToken: token}))
	if len(token) != 64 || connect.CodeOf(err) != connect.CodePermissionDenied {
		h.t.Fatalf("an outsider with the token (%d bytes) = %v", len(token), connect.CodeOf(err))
	}

	h.readSession(conn, "session", id)
	if strings.Contains(fmt.Sprint(h.seen), token) {
		h.t.Error("an answer of the host holds the token")
	}
	// Stopped here, so that what it wrote last is read below.
	h.stop()
	h.ended = true
	if strings.Contains(h.proc.stderr.String(), token) {
		h.t.Error("the host wrote the token to stderr")
	}
	requireNoFileHolds(h.t, h.dataDir, token)
}

// requireNoFileHolds reads every file under dir: the store, its journal and the logs.
func requireNoFileHolds(t *testing.T, dir, text string) {
	t.Helper()
	root := os.DirFS(dir)
	read := 0
	err := fs.WalkDir(root, ".", func(path string, entry fs.DirEntry, err error) error {
		if err != nil || !entry.Type().IsRegular() {
			return err
		}
		raw, err := fs.ReadFile(root, path)
		if err != nil {
			return fmt.Errorf("read %s: %w", path, err)
		}
		read++
		if bytes.Contains(raw, []byte(text)) {
			t.Errorf("%s holds the token", path)
		}
		return nil
	})
	if err != nil || read == 0 {
		t.Fatalf("read %d files: %v", read, err)
	}
}

// probeSessionTools is the vendor's side: it publishes its token for the test,
// then what the host answered it.
func probeSessionTools() {
	token, _ := config.ProcessEnv{}.Lookup(app.SessionTokenEnv)
	publish(sessionTokenAnswer, token)
	command, args, ok := fugueServerOf(os.Args)
	if !ok || token == "" {
		publish(sessionToolsAnswer, "no token or no bridge was handed over")
		return
	}
	bridged := askThroughBridge(command, args)
	direct := askAsSession(args[len(args)-1], token)
	seen := make([]string, 0, 1+len(bridged)+len(direct))
	seen = append(seen, "argv holds the token: "+strconv.FormatBool(strings.Contains(strings.Join(os.Args, "\x00"), token)))
	seen = append(append(seen, bridged...), direct...)
	publish(sessionToolsAnswer, strings.Join(seen, "\n"))
}

// fugueServerOf is the bridge the vendor was told to start.
func fugueServerOf(argv []string) (command string, args []string, ok bool) {
	for i := range len(argv) - 1 {
		var config mcpConfigFile
		if argv[i] == "--mcp-config" && json.Unmarshal([]byte(argv[i+1]), &config) == nil {
			server, found := config.MCPServers["fugue"]
			return server.Command, server.Args, found && len(server.Args) > 0
		}
	}
	return "", nil, false
}

type bridgeReply struct {
	ID     int `json:"id"`
	Result struct {
		Instructions string            `json:"instructions"`
		Tools        []json.RawMessage `json:"tools"`
		IsError      bool              `json:"isError"`
		Content      []struct {
			Text string `json:"text"`
		} `json:"content"`
	} `json:"result"`
}

// isPreamble reports whether instructions are the fixed preamble of the hosts.
func isPreamble(instructions string) bool {
	return strings.HasPrefix(instructions, "Unverified (verified=false)") &&
		strings.HasSuffix(instructions, "invalidate workspace memory.")
}

// askThroughBridge runs the bridge as the vendor does: a child of its own
// process, which inherits the token.
func askThroughBridge(command string, args []string) []string {
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	defer cancel()
	bridge := exec.CommandContext(ctx, command)
	bridge.Args = append(bridge.Args, args...)
	in, inErr := bridge.StdinPipe()
	out, outErr := bridge.StdoutPipe()
	if inErr != nil || outErr != nil || bridge.Start() != nil {
		return []string{"the bridge did not start"}
	}
	lines := bufio.NewScanner(out)
	ask := func(request string) (reply bridgeReply) {
		if _, err := in.Write([]byte(request + "\n")); err != nil {
			return reply
		}
		for lines.Scan() {
			var got bridgeReply
			if json.Unmarshal(lines.Bytes(), &got) == nil && got.ID != 0 {
				return got
			}
		}
		return reply
	}
	first := ask(`{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"fake-claude","version":"1.0"}}}`)
	if _, err := in.Write([]byte(`{"jsonrpc":"2.0","method":"notifications/initialized"}` + "\n")); err != nil {
		return []string{"the bridge closed its input"}
	}
	listed := ask(`{"jsonrpc":"2.0","id":2,"method":"tools/list"}`)
	called := ask(`{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"fugue_memory_get","arguments":{}}}`)
	text := ""
	if len(called.Result.Content) > 0 {
		text = called.Result.Content[0].Text
	}
	if in.Close() != nil || bridge.Wait() != nil {
		return []string{"the bridge did not end cleanly"}
	}
	return []string{
		"bridge instructions: " + strconv.FormatBool(isPreamble(first.Result.Instructions)),
		"bridge tools: " + strconv.Itoa(len(listed.Result.Tools)),
		"bridge call: " + strconv.FormatBool(called.Result.IsError) + " " + text,
	}
}

func answeredWith(err error) string {
	if err == nil {
		return "ok"
	}
	return connect.CodeOf(err).String()
}

func refusedWith(err error) string {
	if err == nil {
		return "ok"
	}
	var refusal *connect.Error
	if !errors.As(err, &refusal) {
		return err.Error()
	}
	return refusal.Code().String() + ": " + refusal.Message()
}

// askAsSession attaches a connection of the vendor's own and then tries what a
// local client would.
func askAsSession(socket, token string) []string {
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	defer cancel()
	hc := unixHTTP(socket)
	defer hc.CloseIdleConnections()
	tools := sessiontoolsv1connect.NewSessionToolServiceClient(hc, probeBaseURL)
	_, attachErr := tools.Attach(ctx, connect.NewRequest(&sessiontoolsv1.AttachRequest{SessionToken: token}))
	listed, listErr := tools.ListTools(ctx, connect.NewRequest(&sessiontoolsv1.ListToolsRequest{}))
	count := 0
	if listErr == nil {
		count = len(listed.Msg.GetTools())
	}
	told, toldErr := tools.GetInstructions(ctx, connect.NewRequest(&sessiontoolsv1.GetInstructionsRequest{}))
	_, callErr := tools.CallTool(ctx, connect.NewRequest(&sessiontoolsv1.CallToolRequest{Name: "fugue_memory_get"}))
	vaults := vaultv1connect.NewVaultServiceClient(hc, probeBaseURL)
	_, vaultErr := vaults.GetStatus(ctx, connect.NewRequest(&vaultv1.GetStatusRequest{}))
	asks := interactionv1connect.NewInteractionServiceClient(hc, probeBaseURL)
	_, pendingErr := asks.ListPending(ctx, connect.NewRequest(&interactionv1.ListPendingRequest{}))
	hosts := hostv1connect.NewHostServiceClient(hc, probeBaseURL)
	_, helloErr := hosts.Hello(ctx, connect.NewRequest(helloAs(hostv1.ClientKind_CLIENT_KIND_APP, "v1")))
	return []string{
		"attach: " + answeredWith(attachErr),
		"list: " + answeredWith(listErr) + " " + strconv.Itoa(count),
		"instructions: " + strconv.FormatBool(toldErr == nil && isPreamble(told.Msg.GetInstructions())),
		"call: " + answeredWith(callErr),
		"vault: " + refusedWith(vaultErr),
		"pending: " + refusedWith(pendingErr),
		"hello on the session connection: " + answeredWith(helloErr),
		"hello on a new connection: " + helloAnswer(socket),
	}
}
