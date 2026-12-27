package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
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
// checks no peer on Attach. What the tools answer is compared on both hosts in
// contract_rust_memorytools_test.go.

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
		"bridge tools: 4",
		"bridge call: false Workspace memory is empty.",
		"bridge write: false true",
		"attach: ok",
		"list: ok 4",
		"instructions: true",
		"call: ok true",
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

// isInstructions reports whether instructions start with the fixed preamble of
// the hosts and go on with the overview of a workspace.
func isInstructions(instructions string) bool {
	_, overview, found := strings.Cut(instructions, "invalidate workspace memory.\n\n")
	return strings.HasPrefix(instructions, "Unverified (verified=false)") && found && overview != ""
}

// bridgeProcess is the bridge the vendor started, spoken to over its pipes.
type bridgeProcess struct {
	cmd   *exec.Cmd
	in    io.WriteCloser
	lines *bufio.Scanner
}

// startVendorBridge runs the bridge as the vendor does, a child of its own process
// which inherits the token, and initializes it.
func startVendorBridge(ctx context.Context, command string, args []string) (*bridgeProcess, bridgeReply, bool) {
	cmd := exec.CommandContext(ctx, command)
	cmd.Args = append(cmd.Args, args...)
	in, inErr := cmd.StdinPipe()
	out, outErr := cmd.StdoutPipe()
	if inErr != nil || outErr != nil || cmd.Start() != nil {
		return nil, bridgeReply{}, false
	}
	b := &bridgeProcess{cmd: cmd, in: in, lines: bufio.NewScanner(out)}
	first := b.ask(1, `"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"fake-claude","version":"1.0"}}`)
	return b, first, b.tell(`{"jsonrpc":"2.0","method":"notifications/initialized"}`)
}

func (b *bridgeProcess) tell(message string) bool {
	_, err := b.in.Write([]byte(message + "\n"))
	return err == nil
}

func (b *bridgeProcess) request(id int, body string) bool {
	return b.tell(`{"jsonrpc":"2.0","id":` + strconv.Itoa(id) + `,` + body + `}`)
}

// ask sends a request and returns its reply; the zero reply when there is none.
func (b *bridgeProcess) ask(id int, body string) (reply bridgeReply) {
	if !b.request(id, body) {
		return reply
	}
	for b.lines.Scan() {
		var got bridgeReply
		if json.Unmarshal(b.lines.Bytes(), &got) == nil && got.ID == id {
			return got
		}
	}
	return reply
}

func (b *bridgeProcess) stop() bool {
	return b.in.Close() == nil && b.cmd.Wait() == nil
}

func toolCallOf(name, arguments string) string {
	return `"method":"tools/call","params":{"name":"` + name + `","arguments":` + arguments + `}`
}

func (r *bridgeReply) text() string {
	if len(r.Result.Content) == 0 {
		return ""
	}
	return r.Result.Content[0].Text
}

// askThroughBridge lists, reads and writes through the bridge.
func askThroughBridge(command string, args []string) []string {
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	defer cancel()
	bridge, first, ok := startVendorBridge(ctx, command, args)
	if !ok {
		return []string{"the bridge did not start"}
	}
	listed := bridge.ask(2, `"method":"tools/list"`)
	read := bridge.ask(3, toolCallOf(memoryOverviewTool, "{}"))
	written := bridge.ask(4, toolCallOf(memoryWriteTool, `{"op":"add","kind":"note","label":"through the bridge","summary":"s"}`))
	if !bridge.stop() {
		return []string{"the bridge did not end cleanly"}
	}
	return []string{
		"bridge instructions: " + strconv.FormatBool(strings.HasPrefix(first.Result.Instructions, "Unverified (verified=false)")),
		"bridge tools: " + strconv.Itoa(len(listed.Result.Tools)),
		"bridge call: " + strconv.FormatBool(read.Result.IsError) + " " + read.text(),
		"bridge write: " + strconv.FormatBool(written.Result.IsError) + " " +
			strconv.FormatBool(strings.HasSuffix(written.text(), "revision=1 verified=false author=agent")),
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
	read, callErr := tools.CallTool(ctx, connect.NewRequest(&sessiontoolsv1.CallToolRequest{Name: memoryOverviewTool}))
	vaults := vaultv1connect.NewVaultServiceClient(hc, probeBaseURL)
	_, vaultErr := vaults.GetStatus(ctx, connect.NewRequest(&vaultv1.GetStatusRequest{}))
	asks := interactionv1connect.NewInteractionServiceClient(hc, probeBaseURL)
	_, pendingErr := asks.ListPending(ctx, connect.NewRequest(&interactionv1.ListPendingRequest{}))
	hosts := hostv1connect.NewHostServiceClient(hc, probeBaseURL)
	_, helloErr := hosts.Hello(ctx, connect.NewRequest(helloAs(hostv1.ClientKind_CLIENT_KIND_APP, "v1")))
	return []string{
		"attach: " + answeredWith(attachErr),
		"list: " + answeredWith(listErr) + " " + strconv.Itoa(count),
		"instructions: " + strconv.FormatBool(toldErr == nil && isInstructions(told.Msg.GetInstructions())),
		"call: " + answeredWith(callErr) + " " + strconv.FormatBool(callErr == nil && strings.Contains(read.Msg.GetText(), "through the bridge")),
		"vault: " + refusedWith(vaultErr),
		"pending: " + refusedWith(pendingErr),
		"hello on the session connection: " + answeredWith(helloErr),
		"hello on a new connection: " + helloAnswer(socket),
	}
}
