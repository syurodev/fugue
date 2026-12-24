package hostapi

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"io"
	"os/exec"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/ids"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// The black-box drill of the Rust MCP bridge (FUG-569): the built binary
// against a real host in a throwaway data directory, through the real
// interaction policy.

func buildRustBridge(t *testing.T) string {
	t.Helper()
	coreDir := filepath.Clean(filepath.Join("..", "..", "core"))
	cmd := exec.CommandContext(t.Context(), "cargo", "build", "--locked", "-p", "fugue-mcp-bridge")
	cmd.Dir = coreDir
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("cargo build fugue-mcp-bridge: %v\n%s", err, out)
	}
	bin, err := filepath.Abs(filepath.Join(coreDir, "target", "debug", "fugue-mcp-bridge"))
	if err != nil {
		t.Fatal(err)
	}
	return bin
}

type rustBridge struct {
	cmd    *exec.Cmd
	in     io.WriteCloser
	out    *bufio.Scanner
	stdout io.Reader
	stderr bytes.Buffer
}

func startRustBridge(t *testing.T, bin, socket, token string) *rustBridge {
	t.Helper()
	// The command idiom of the fake vendor: the path is the binary this test built.
	b := &rustBridge{cmd: exec.CommandContext(t.Context(), "sh")}
	b.cmd.Path = bin
	b.cmd.Args = []string{bin, "mcp-bridge", "--socket", socket}
	b.cmd.Env = []string{app.SessionTokenEnv + "=" + token}
	b.cmd.Stderr = &b.stderr
	in, err := b.cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	out, err := b.cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	b.in, b.stdout, b.out = in, out, bufio.NewScanner(out)
	b.out.Buffer(make([]byte, 0, 64<<10), 4<<20)
	if err := b.cmd.Start(); err != nil {
		t.Fatal(err)
	}
	return b
}

func (b *rustBridge) send(t *testing.T, line string) {
	t.Helper()
	if _, err := io.WriteString(b.in, line+"\n"); err != nil {
		t.Fatal(err)
	}
}

type rustReply struct {
	ID     int `json:"id"`
	Result struct {
		ProtocolVersion string `json:"protocolVersion"`
		IsError         bool   `json:"isError"`
		Content         []struct {
			Text string `json:"text"`
		} `json:"content"`
		Tools []struct {
			Name string `json:"name"`
		} `json:"tools"`
	} `json:"result"`
}

func (b *rustBridge) reply(t *testing.T, id int) rustReply {
	t.Helper()
	// The log is not read here: the bridge may still be writing it.
	if !b.out.Scan() {
		t.Fatalf("no reply %d: %v", id, b.out.Err())
	}
	var r rustReply
	if err := json.Unmarshal(b.out.Bytes(), &r); err != nil || r.ID != id {
		t.Fatalf("reply %d = %s, %v", id, b.out.Bytes(), err)
	}
	return r
}

func (b *rustBridge) text(t *testing.T, id int) (string, bool) {
	t.Helper()
	r := b.reply(t, id)
	if len(r.Result.Content) != 1 {
		t.Fatalf("reply %d has no single content: %+v", id, r)
	}
	return r.Result.Content[0].Text, r.Result.IsError
}

// finish waits for a bridge whose input is closed and returns what it logged.
func (b *rustBridge) finish(t *testing.T) string {
	t.Helper()
	if _, err := io.Copy(io.Discard, b.stdout); err != nil {
		t.Fatal(err)
	}
	if err := b.cmd.Wait(); err != nil {
		t.Fatalf("the bridge did not exit cleanly: %v, stderr %s", err, b.stderr.String())
	}
	return b.stderr.String()
}

func TestRustBridgeDrillAgainstTheGoHost(t *testing.T) {
	t.Parallel()
	bin := buildRustBridge(t)
	var ran atomic.Bool
	deploy := confirmingTool("fugue_test_deploy", func(context.Context, string, json.RawMessage) (string, error) {
		ran.Store(true)
		return "deployed", nil
	})
	v := startVendorHostWith(t, true, func(deps *app.HostDeps, sockPath string) {
		deps.Random = ids.NewDeterministic(sessionTokenSeed)
		deps.Bridge = app.VendorBridge{Binary: bin, Socket: sockPath}
		deps.TestFugueTools = []*app.FugueTool{echoTool(), deploy}
	})
	sessionID := v.readySession(t, "rust-bridge-start", "", t.TempDir())
	token := sessionTokens(t, 1)[0]

	b := startRustBridge(t, bin, v.sockPath, token)
	assertRustBridgeTools(t, b, sessionID)
	assertRustBridgeCancels(t, v, b)
	if logged := b.finish(t); strings.Contains(logged, token) {
		t.Fatalf("the token reached the log: %s", logged)
	}
	if ran.Load() {
		t.Fatal("a tool nobody approved ran")
	}
	assertRustBridgeRefusesAWrongToken(t, bin, v.sockPath)
}

func assertRustBridgeTools(t *testing.T, b *rustBridge, sessionID string) {
	t.Helper()
	b.send(t, `{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"drill","version":"1"}}}`)
	if got := b.reply(t, 1).Result.ProtocolVersion; got != mcpDrillVersion {
		t.Fatalf("protocolVersion = %q", got)
	}
	b.send(t, `{"jsonrpc":"2.0","method":"notifications/initialized"}`)
	b.send(t, `{"jsonrpc":"2.0","id":2,"method":"tools/list"}`)
	names := map[string]bool{}
	for _, tool := range b.reply(t, 2).Result.Tools {
		names[tool.Name] = true
	}
	if !names[testEchoTool] || !names["fugue_test_deploy"] {
		t.Fatalf("tools/list = %v", names)
	}
	b.send(t, `{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"`+testEchoTool+`","arguments":{"msg":"hi"}}}`)
	if text, isError := b.text(t, 3); isError || text != "echo:"+sessionID+`:{"msg":"hi"}` {
		t.Fatalf("echo = %q, %v", text, isError)
	}
	b.send(t, `{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"fugue_no_such_tool","arguments":{}}}`)
	if text, isError := b.text(t, 4); !isError || text == "" || text == "the fugue host could not be reached" {
		t.Fatalf("an unknown tool = %q, %v, want the host's own refusal", text, isError)
	}
}

const mcpDrillVersion = "2025-06-18"

// assertRustBridgeCancels: a call waiting for the user does not block the
// bridge, and cancelling it withdraws the question in the host.
func assertRustBridgeCancels(t *testing.T, v *vendorHost, b *rustBridge) {
	t.Helper()
	stream, err := v.host.Subscribe(streamCtx(t), connect.NewRequest(&hostv1.SubscribeRequest{Topic: app.TopicInteraction}))
	if err != nil {
		t.Fatal(err)
	}
	defer closeQuietly(stream)
	await := func(kind string) {
		for {
			if event := recv(t, stream).GetEvent(); event != nil && event.Type == kind {
				return
			}
		}
	}
	b.send(t, `{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"fugue_test_deploy","arguments":{"env":"prod"}}}`)
	await(app.EventInteractionRequested)
	b.send(t, `{"jsonrpc":"2.0","id":6,"method":"ping"}`)
	b.reply(t, 6)
	b.send(t, `{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":5}}`)
	await(app.EventInteractionResolved)
	// Closing the input withdraws a second question the same way.
	b.send(t, `{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"fugue_test_deploy","arguments":{"env":"prod"}}}`)
	await(app.EventInteractionRequested)
	if err := b.in.Close(); err != nil {
		t.Fatal(err)
	}
	await(app.EventInteractionResolved)
}

func assertRustBridgeRefusesAWrongToken(t *testing.T, bin, socket string) {
	t.Helper()
	b := startRustBridge(t, bin, socket, "another-token")
	if b.out.Scan() {
		t.Fatalf("a refused bridge wrote %s", b.out.Bytes())
	}
	if err := b.out.Err(); err != nil {
		t.Fatal(err)
	}
	if err := b.cmd.Wait(); err == nil {
		t.Fatal("a wrong token attached")
	}
	if logged := b.stderr.String(); !strings.Contains(logged, "permission_denied") || strings.Contains(logged, "another-token") {
		t.Fatalf("log of a refused attach = %s", logged)
	}
}
