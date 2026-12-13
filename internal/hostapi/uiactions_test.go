package hostapi

import (
	"encoding/json"
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/platform/errcode"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	sessiontoolsv1 "github.com/syurodev/fugue/pkg/pb/fugue/sessiontools/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/sessiontools/v1/sessiontoolsv1connect"
	uiactionsv1 "github.com/syurodev/fugue/pkg/pb/fugue/uiactions/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/uiactions/v1/uiactionsv1connect"
)

// The agent-facing tool names, shared with the tool-list assertions of the
// session tests.
const (
	uiListScreensTool = "fugue_ui_list_screens"
	uiOpenTool        = "fugue_ui_open"
	uiPrefillTool     = "fugue_ui_prefill"
	uiVaultListArgs   = `{"screen":"secrets.list"}`
)

func callUITool(t *testing.T, c sessiontoolsv1connect.SessionToolServiceClient, name, args string) *sessiontoolsv1.CallToolResponse {
	t.Helper()
	res, err := c.CallTool(t.Context(), connect.NewRequest(&sessiontoolsv1.CallToolRequest{Name: name, Arguments: []byte(args)}))
	if err != nil {
		t.Fatalf("CallTool %s: %v", name, err)
	}
	return res.Msg
}

func TestUIAE04MuteUISessionRefusesEveryoneButTheApp(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	sessionID := v.readySession(t, "ui-mute-deny", wsID, "")
	for _, tc := range []struct {
		name   string
		client func(t *testing.T) uiactionsv1connect.UiActionsServiceClient
	}{
		{"unidentified client", func(t *testing.T) uiactionsv1connect.UiActionsServiceClient {
			t.Helper()
			_, hc := newTestClient(t, v.sockPath)
			return uiactionsv1connect.NewUiActionsServiceClient(hc, testBaseURL)
		}},
		{"command line client", func(t *testing.T) uiactionsv1connect.UiActionsServiceClient {
			t.Helper()
			host, hc := newTestClient(t, v.sockPath)
			if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
				t.Fatal(err)
			}
			return uiactionsv1connect.NewUiActionsServiceClient(hc, testBaseURL)
		}},
		{"agent session client", func(t *testing.T) uiactionsv1connect.UiActionsServiceClient {
			t.Helper()
			_, hc, err := attachSession(t, v.sockPath, sessionTokens(t, 1)[0])
			if err != nil {
				t.Fatal(err)
			}
			return uiactionsv1connect.NewUiActionsServiceClient(hc, testBaseURL)
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			c := tc.client(t)
			// A real session and screen and a made-up pair get the same
			// answer: the principal is decided before the body is used.
			for _, req := range []*uiactionsv1.MuteUISessionRequest{
				{SessionId: sessionID, Screen: "ssh.config"},
				{SessionId: "forged", Screen: "no.such"},
				{},
			} {
				_, err := c.MuteUISession(t.Context(), connect.NewRequest(req))
				assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
			}
		})
	}
}

// uiWire is the host, the agent's session client and the app window of one
// UIA-E12 test.
type uiWire struct {
	v         *vendorHost
	sess      sessiontoolsv1connect.SessionToolServiceClient
	sessionID string
	topic     string
}

func newUIWire(t *testing.T) *uiWire {
	t.Helper()
	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	sessionID := v.readySession(t, "ui-wire", wsID, "")
	sess, _, err := attachSession(t, v.sockPath, sessionTokens(t, 1)[0])
	if err != nil {
		t.Fatal(err)
	}
	return &uiWire{v: v, sess: sess, sessionID: sessionID, topic: "ui:" + wsID}
}

func (w *uiWire) wantAnswer(t *testing.T, args, status string) {
	t.Helper()
	res := callUITool(t, w.sess, uiOpenTool, args)
	if res.GetIsError() || !strings.Contains(res.GetText(), status) {
		t.Fatalf("open = %+v, want %s", res, status)
	}
}

// onlyTheAppMaySubscribe checks that the command line client is denied the topic.
func (w *uiWire) onlyTheAppMaySubscribe(t *testing.T) {
	t.Helper()
	cliHost, _ := newTestClient(t, w.v.sockPath)
	if _, err := cliHost.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
		t.Fatal(err)
	}
	denied, err := cliHost.Subscribe(t.Context(), connect.NewRequest(&hostv1.SubscribeRequest{Topic: w.topic}))
	if err == nil {
		denied.Receive()
		err = denied.Err()
	}
	assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
}

func assertUIRequestEvent(t *testing.T, stream *connect.ServerStreamForClient[hostv1.SubscribeResponse], sessionID string) {
	t.Helper()
	if !stream.Receive() {
		t.Fatalf("no event: %v", stream.Err())
	}
	ev := stream.Msg().GetEvent()
	var payload map[string]any
	if ev == nil || ev.GetType() != "ui.request" || json.Unmarshal(ev.GetPayload(), &payload) != nil {
		t.Fatalf("event = %+v", stream.Msg())
	}
	if payload["kind"] != "open" || payload["screen"] != "secrets.list" || payload["session_id"] != sessionID || payload["request_id"] == "" || payload["expires_at"] == "" {
		t.Fatalf("payload = %v", payload)
	}
}

// UIA-E12 and UIA-E09 over the wire: an agent's tool call reaches the app
// window that subscribed to its workspace, the app mutes the session, and the
// next call is declined; other principals cannot subscribe.
func TestUIAE12AgentToolReachesTheAppWindowOverTheUITopic(t *testing.T) {
	t.Parallel()
	w := newUIWire(t)
	w.onlyTheAppMaySubscribe(t)

	// With no window subscribed the answer is no_window and nothing is kept.
	w.wantAnswer(t, uiVaultListArgs, `"no_window"`)

	appHost, appHTTP := newTestClient(t, w.v.sockPath)
	if _, err := appHost.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatal(err)
	}
	stream := subscribeAndReadSnapshot(t, t.Context(), appHost, w.topic)
	closeLimitStream(t, stream)
	if snap := stream.Msg().GetSnapshot(); string(snap.GetState()) != "{}" || snap.GetSequence() != 0 {
		t.Fatalf("snapshot = %q at %d, want an empty one: the earlier request was not kept", snap.GetState(), snap.GetSequence())
	}

	w.wantAnswer(t, uiVaultListArgs, `"delivered"`)
	assertUIRequestEvent(t, stream, w.sessionID)

	// The app declines a draft: the host mutes the screen for the session.
	ui := uiactionsv1connect.NewUiActionsServiceClient(appHTTP, testBaseURL)
	if _, err := ui.MuteUISession(t.Context(), connect.NewRequest(&uiactionsv1.MuteUISessionRequest{SessionId: w.sessionID, Screen: "secrets.list"})); err != nil {
		t.Fatalf("MuteUISession: %v", err)
	}
	w.wantAnswer(t, uiVaultListArgs, `"declined"`)
	_, err := ui.MuteUISession(t.Context(), connect.NewRequest(&uiactionsv1.MuteUISessionRequest{SessionId: w.sessionID, Screen: "no.such"}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.InvalidArgument)
}
