package hostapi

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	accountsv1connect "github.com/syurodev/fugue/pkg/pb/fugue/accounts/v1/accountsv1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1/transcriptv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
	workspacev1 "github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1/workspacev1connect"
)

const testFugueOrigin = "fugue"

// vendorHost is a real host on a real socket whose Claude adapter runs this
// test binary as the vendor CLI.
type vendorHost struct {
	hp          *app.HostProcess
	srv         *Server
	dataDir     string
	sockPath    string
	fugueHome   string
	host        hostv1connect.HostServiceClient
	vendors     vendorsv1connect.VendorServiceClient
	composer    vendorsv1connect.ComposerServiceClient
	accounts    accountsv1connect.AccountServiceClient
	transcripts transcriptv1connect.TranscriptServiceClient
	workspaces  workspacev1connect.WorkspaceServiceClient
}

func startVendorHost(t *testing.T, unlock bool) *vendorHost {
	t.Helper()
	return startVendorHostWith(t, unlock, nil)
}

// startVendorHostWith lets a test complete the host's dependencies — the
// randomness port, the MCP bridge, test tools — before the host starts.
func startVendorHostWith(t *testing.T, unlock bool, configure func(deps *app.HostDeps, sockPath string)) *vendorHost {
	t.Helper()
	dir := shortDir(t)
	if unlock {
		cheapvault.SeedDataDir(t, dir)
	}
	fugueHome := filepath.Join(t.TempDir(), "Fugue")
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	clk := testutil.OSClock()
	sock, err := ListenSocket(t.Context(), SocketOptions{DataDir: dir})
	if err != nil {
		t.Fatal(err)
	}
	srv := NewServer(ServerConfig{Socket: sock, DataDir: dir, IDs: ids.NewUUIDv7(clk, ids.NewDeterministic("conn")), HostUID: int64(os.Getuid())})
	deps := &app.HostDeps{
		DataDir: dir, WorkspaceEnv: config.MapEnv{config.EnvFugueHome: fugueHome},
		Config: app.HostConfig{HostVersion: testHostE2EVersion, APIVersions: []string{"v1"}},
		Clock:  clk, IDs: ids.NewUUIDv7(clk, ids.NewDeterministic("host")), Transport: srv, VendorBinary: exe,
		// The vendor budgets are wall-clock limits that a -race run on a busy
		// runner can exceed with no fault in the code; this clock never advances,
		// so no vendor command expires and each test waits on its real condition.
		VendorDeadlineClock: clock.NewFake(time.Unix(0, 0)),
	}
	if configure != nil {
		configure(deps, sock.Path)
	}
	hp, err := app.StartHost(t.Context(), deps)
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
	if unlock {
		cheapvault.Unlock(t, hp.Vault())
	}
	host, httpClient := newTestClient(t, sock.Path)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatal(err)
	}
	return &vendorHost{
		hp: hp, srv: srv, dataDir: dir, sockPath: sock.Path, fugueHome: fugueHome, host: host,
		vendors:     vendorsv1connect.NewVendorServiceClient(httpClient, "http://fugue"),
		composer:    vendorsv1connect.NewComposerServiceClient(httpClient, "http://fugue"),
		accounts:    accountsv1connect.NewAccountServiceClient(httpClient, "http://fugue"),
		transcripts: transcriptv1connect.NewTranscriptServiceClient(httpClient, "http://fugue"),
		workspaces:  workspacev1connect.NewWorkspaceServiceClient(httpClient, "http://fugue"),
	}
}

// workspaceWithRoot creates a workspace whose single root "main" is root.
func (v *vendorHost) workspaceWithRoot(t *testing.T, root string) string {
	t.Helper()
	created, err := v.workspaces.CreateWorkspace(t.Context(), connect.NewRequest(&workspacev1.CreateWorkspaceRequest{Name: "vendor-ws"}))
	if err != nil {
		t.Fatal(err)
	}
	ws := created.Msg.Workspace
	raw := []byte("name = \"vendor-ws\"\n[[roots]]\nname = \"main\"\npath = \"" + filepath.ToSlash(root) + "\"\naccess = \"rw\"\n")
	if _, err := v.workspaces.UpdateWorkspaceConfig(t.Context(), connect.NewRequest(&workspacev1.UpdateWorkspaceConfigRequest{Id: ws.Id, RawToml: raw, ExpectedHash: ws.ConfigHash})); err != nil {
		t.Fatal(err)
	}
	return ws.Id
}

func (v *vendorHost) start(t *testing.T, commandID, workspaceID string) *vendorsv1.VendorSession {
	t.Helper()
	res, err := v.vendors.StartSession(t.Context(), connect.NewRequest(&vendorsv1.StartSessionRequest{
		CommandId: commandID, Vendor: vendorsv1.Vendor_VENDOR_CLAUDE, WorkspaceId: workspaceID,
		Profile: &vendorsv1.SessionProfile{Model: "fake-model", Effort: "high"},
	}))
	if err != nil {
		t.Fatal(err)
	}
	return res.Msg.Session
}

func (v *vendorHost) send(t *testing.T, commandID, sessionID, text string) error {
	t.Helper()
	if _, err := v.vendors.Send(t.Context(), connect.NewRequest(&vendorsv1.SendRequest{CommandId: commandID, SessionId: sessionID, Text: text})); err != nil {
		return fmt.Errorf("send: %w", err)
	}
	return nil
}

func subscribeVendorSessions(t *testing.T, host hostv1connect.HostServiceClient, cursor *hostv1.EventCursor) *connect.ServerStreamForClient[hostv1.SubscribeResponse] {
	t.Helper()
	stream, err := host.Subscribe(streamCtx(t), connect.NewRequest(&hostv1.SubscribeRequest{Topic: app.TopicVendorSessions, Cursor: cursor}))
	if err != nil {
		t.Fatal(err)
	}
	return stream
}

type vendorChange struct {
	SessionID string `json:"session_id"`
	State     string `json:"state"`
}

// awaitVendorState reads the vendor-sessions stream until the session reaches
// state and returns that event.
func awaitVendorState(t *testing.T, stream *connect.ServerStreamForClient[hostv1.SubscribeResponse], sessionID, state string) *hostv1.HostEvent {
	t.Helper()
	for {
		event := recv(t, stream).GetEvent()
		if event == nil {
			continue
		}
		var change vendorChange
		if err := json.Unmarshal(event.Payload, &change); err != nil {
			t.Fatal(err)
		}
		if change.SessionID == sessionID && change.State == state {
			return event
		}
	}
}

func TestVendorRPCEndToEndWithFakeVendor(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	stream := subscribeVendorSessions(t, v.host, nil)
	snapshot := recv(t, stream).GetSnapshot()
	if snapshot == nil || snapshot.Sequence != 0 || string(snapshot.State) != `{"sessions":[]}` {
		t.Fatalf("initial vendor-sessions snapshot = %+v", snapshot)
	}
	assertFakeVendorProbe(t, v)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	session := v.start(t, "start-1", wsID)
	created := awaitVendorState(t, stream, session.SessionId, "starting")
	if created.Type != app.EventVendorSessionCreated {
		t.Fatalf("first session event = %q, want created", created.Type)
	}
	awaitVendorState(t, stream, session.SessionId, "ready")
	runTurns(t, v, stream, session.SessionId)
	closeAndList(t, v, stream, session.SessionId, wsID, created.Sequence)
	assertVendorCatchUp(t, v.host, snapshot.IncarnationId, created.Sequence, session.SessionId)
}

func assertFakeVendorProbe(t *testing.T, v *vendorHost) {
	t.Helper()
	probe, err := v.vendors.ProbeVendors(t.Context(), connect.NewRequest(&vendorsv1.ProbeVendorsRequest{}))
	if err != nil {
		t.Fatal(err)
	}
	if got := probe.Msg.Probes; len(got) != 1 || got[0].Version != fakeVendorVersion || !got[0].Capability.Steer {
		t.Fatalf("probe = %+v", got)
	}
}

func TestListCommandsHidesTerminalCommandsAndListsTheFugueGroup(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	stream := subscribeVendorSessions(t, v.host, nil)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	session := v.start(t, "commands-start", wsID)
	revision := awaitCommandRevision(t, stream, session.SessionId, 0)
	listed, err := v.vendors.ListCommands(t.Context(), connect.NewRequest(&vendorsv1.ListCommandsRequest{SessionId: session.SessionId}))
	if err != nil {
		t.Fatal(err)
	}
	if listed.Msg.CommandsRevision < revision || len(listed.Msg.Groups) != 2 {
		t.Fatalf("commands = %+v; want two groups at revision >= %d", listed.Msg, revision)
	}
	assertListedVendorCommands(t, listed.Msg.Groups[0])
	assertListedFugueCommands(t, listed.Msg.Groups[1])
}

func assertListedVendorCommands(t *testing.T, group *vendorsv1.CommandGroup) {
	t.Helper()
	if group.Name != "vendor" || len(group.VendorCommands) != 2 || group.VendorCommands[0].Name != "clear" || group.VendorCommands[1].Name != "compact" {
		t.Fatalf("vendor group = %+v; terminal commands should be hidden in vendor order", group)
	}
	// The description is mapped onto the view, already cleaned to one line.
	if got := group.VendorCommands[0].Description; got != "Start over with empty context" {
		t.Fatalf("clear description = %q, want the cleaned vendor text", got)
	}
	if got := group.VendorCommands[1].Description; got != "Free up context" {
		t.Fatalf("compact description = %q", got)
	}
}

func assertListedFugueCommands(t *testing.T, group *vendorsv1.CommandGroup) {
	t.Helper()
	if group.Name != testFugueOrigin || len(group.FugueCommands) != 3 {
		t.Fatalf("Fugue group = %+v", group)
	}
	want := []struct{ name, owner string }{{"/fugue:team", "F11.2"}, {"/fugue:solo", "F11.2"}, {"/fugue:account", "F9.10"}}
	for i, command := range group.FugueCommands {
		if command.Name != want[i].name || command.Owner != want[i].owner || command.Available {
			t.Fatalf("registered Fugue commands = %+v", group.FugueCommands)
		}
	}
}

func TestFugueCommandsNeverReachTheVendor(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	stream := subscribeVendorSessions(t, v.host, nil)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	session := v.start(t, "fugue-command-start", wsID)
	awaitCommandRevision(t, stream, session.SessionId, 0)
	before, err := v.transcripts.TranscriptPage(t.Context(), connect.NewRequest(&transcriptv1.TranscriptPageRequest{SessionId: session.SessionId}))
	if err != nil {
		t.Fatal(err)
	}
	for i, text := range []string{" /fugue:team", "\u3000/fugue:unknown"} {
		_, callErr := v.vendors.Send(t.Context(), connect.NewRequest(&vendorsv1.SendRequest{
			CommandId: fmt.Sprintf("fugue-command-%d", i), SessionId: session.SessionId, Text: text,
		}))
		want := errcode.VendorUnknownCommand
		if i == 0 {
			want = errcode.VendorCommandUnavailable
		}
		assertConnectCode(t, callErr, connect.CodeInvalidArgument, want)
	}
	after, err := v.transcripts.TranscriptPage(t.Context(), connect.NewRequest(&transcriptv1.TranscriptPageRequest{SessionId: session.SessionId}))
	if err != nil || len(after.Msg.Entries) != len(before.Msg.Entries) {
		t.Fatalf("transcript after rejected commands = %d entries, %v; before = %d", len(after.Msg.Entries), err, len(before.Msg.Entries))
	}
}

func TestCommandListChangeIsAnnouncedOnTheVendorSessionsTopic(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	stream := subscribeVendorSessions(t, v.host, nil)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	session := v.start(t, "commands-change-start", wsID)
	initialRevision := awaitCommandRevision(t, stream, session.SessionId, 0)
	if err := v.send(t, "commands-change-input", session.SessionId, "change-commands"); err != nil {
		t.Fatal(err)
	}
	// Other command groups (Fugue's own) bump the revision too, so the first
	// higher revision is not necessarily the vendor's change: keep reading
	// announcements until a listing at or after one carries the new command. The
	// stream's own deadline fails the test if it never does.
	seen := initialRevision
	for {
		announced := awaitCommandRevision(t, stream, session.SessionId, seen)
		listed, err := v.vendors.ListCommands(t.Context(), connect.NewRequest(&vendorsv1.ListCommandsRequest{SessionId: session.SessionId}))
		if err != nil {
			t.Fatal(err)
		}
		if listed.Msg.CommandsRevision < announced {
			t.Fatalf("listing revision %d is behind the announced revision %d", listed.Msg.CommandsRevision, announced)
		}
		if vendorCommands := listed.Msg.Groups[0].VendorCommands; len(vendorCommands) == 2 && vendorCommands[1].Name == "new-command" {
			return
		}
		seen = max(announced, listed.Msg.CommandsRevision)
	}
}

func awaitCommandRevision(t *testing.T, stream *connect.ServerStreamForClient[hostv1.SubscribeResponse], sessionID string, after uint64) uint64 {
	t.Helper()
	for {
		message := recv(t, stream)
		event := message.GetEvent()
		if event == nil {
			continue
		}
		var payload struct {
			SessionID        string `json:"session_id"`
			CommandsRevision uint64 `json:"commands_revision"`
		}
		if err := json.Unmarshal(event.Payload, &payload); err != nil {
			t.Fatal(err)
		}
		if payload.SessionID == sessionID && payload.CommandsRevision > after {
			return payload.CommandsRevision
		}
	}
}

func TestTranscriptTopicsCarryProtoPayloadsWithoutGap(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	session := v.start(t, "transcript-topic-start", wsID)
	vendorStream := subscribeVendorSessions(t, v.host, nil)
	checkLockedTranscriptSnapshot(t, v, session.SessionId)
	cheapvault.Unlock(t, v.hp.Vault())
	awaitVendorState(t, vendorStream, session.SessionId, "ready")
	sessionID := session.SessionId
	checkTranscriptEventSequence(t, v, sessionID)
	checkTranscriptDeltaPayloads(t, sessionID)
}

func checkLockedTranscriptSnapshot(t *testing.T, v *vendorHost, sessionID string) {
	t.Helper()
	v.hp.Vault().Lock()
	stream, err := v.host.Subscribe(streamCtx(t), connect.NewRequest(&hostv1.SubscribeRequest{Topic: app.TopicTranscript + sessionID}))
	if err != nil {
		t.Fatal(err)
	}
	snapshot := recv(t, stream).GetSnapshot()
	var decoded transcriptv1.TranscriptSnapshot
	if snapshot == nil {
		t.Fatal("missing locked transcript snapshot")
	}
	if unmarshalErr := proto.Unmarshal(snapshot.State, &decoded); unmarshalErr != nil || decoded.Sequence != snapshot.Sequence || !decoded.ContentLocked {
		t.Fatalf("locked initial snapshot = %+v / %+v, %v", snapshot, &decoded, unmarshalErr)
	}
}

func checkTranscriptEventSequence(t *testing.T, v *vendorHost, sessionID string) {
	t.Helper()
	stream, err := v.host.Subscribe(streamCtx(t), connect.NewRequest(&hostv1.SubscribeRequest{Topic: app.TopicTranscript + sessionID}))
	if err != nil {
		t.Fatal(err)
	}
	snapshot := recv(t, stream).GetSnapshot()
	var decoded transcriptv1.TranscriptSnapshot
	if err := proto.Unmarshal(snapshot.State, &decoded); err != nil || decoded.Sequence != snapshot.Sequence || decoded.ContentLocked {
		t.Fatalf("unlocked initial snapshot = %+v / %+v, %v", snapshot, &decoded, err)
	}
	if err := v.send(t, "transcript-topic-send", sessionID, "stream message"); err != nil {
		t.Fatal(err)
	}
	stateSequence := checkTranscriptStateEvent(t, stream, snapshot.Sequence)
	checkTranscriptItemEvent(t, stream, stateSequence)
}

func checkTranscriptStateEvent(t *testing.T, stream *connect.ServerStreamForClient[hostv1.SubscribeResponse], snapshotSequence uint64) uint64 {
	t.Helper()
	state := recv(t, stream).GetEvent()
	if state == nil || state.Sequence != snapshotSequence+1 || state.Type != app.EventTranscriptState {
		t.Fatalf("state event = %+v; want sequence after snapshot %d", state, snapshotSequence)
	}
	var statePayload transcriptv1.TranscriptStateEvent
	if decodeErr := proto.Unmarshal(state.Payload, &statePayload); decodeErr != nil || statePayload.TurnOrigin != testFugueOrigin {
		t.Fatalf("transcript state protobuf = %+v, %v", &statePayload, decodeErr)
	}
	return state.Sequence
}

func checkTranscriptItemEvent(t *testing.T, stream *connect.ServerStreamForClient[hostv1.SubscribeResponse], stateSequence uint64) {
	t.Helper()
	itemEvent := recv(t, stream).GetEvent()
	if itemEvent == nil || itemEvent.Sequence != stateSequence+1 || itemEvent.Type != app.EventTranscriptItem {
		t.Fatalf("item event = %+v; want sequence after state event %d", itemEvent, stateSequence)
	}
	var item transcriptv1.TranscriptItemEvent
	if decodeErr := proto.Unmarshal(itemEvent.Payload, &item); decodeErr != nil || item.ItemId == "" || item.TurnOrigin != testFugueOrigin {
		t.Fatalf("transcript item protobuf = %+v, %v", &item, decodeErr)
	}
}

func checkTranscriptDeltaPayloads(t *testing.T, sessionID string) {
	t.Helper()
	topic := app.TopicTranscriptDelta + sessionID
	snapshot, err := transcriptSnapshotProto(topic, []byte(`{"content_locked":true,"items":[]}`))
	if err != nil {
		t.Fatal(err)
	}
	var decoded transcriptv1.TranscriptDeltaSnapshot
	if decodeErr := proto.Unmarshal(snapshot, &decoded); decodeErr != nil || !decoded.ContentLocked {
		t.Fatalf("delta snapshot protobuf = %+v, %v", &decoded, decodeErr)
	}
	payload, err := transcriptEventProto(topic, app.EventTranscriptDelta, []byte(`{"item_id":"i","base_revision":7,"view":{"text":"redacted"}}`))
	if err != nil {
		t.Fatal(err)
	}
	var delta transcriptv1.TranscriptDelta
	if err := proto.Unmarshal(payload, &delta); err != nil || delta.ItemId != "i" || delta.BaseRevision != 7 {
		t.Fatalf("delta protobuf = %+v, %v", &delta, err)
	}
}

// closeAndList closes the session, checks that a closed session is not
// resumable and that the list is ahead of the created event.
func closeAndList(t *testing.T, v *vendorHost, stream *connect.ServerStreamForClient[hostv1.SubscribeResponse], sessionID, wsID string, createdSeq uint64) {
	t.Helper()
	closed, err := v.vendors.CloseSession(t.Context(), connect.NewRequest(&vendorsv1.CloseSessionRequest{CommandId: "close-1", SessionId: sessionID}))
	if err != nil || closed.Msg.Status != vendorsv1.OperationStatus_OPERATION_STATUS_DONE {
		t.Fatalf("close = %v, %v", closed, err)
	}
	awaitVendorState(t, stream, sessionID, "closed")
	listed, err := v.vendors.ListSessions(t.Context(), connect.NewRequest(&vendorsv1.ListSessionsRequest{}))
	if err != nil || len(listed.Msg.Sessions) != 1 || listed.Msg.Sessions[0].State != "closed" || !listed.Msg.Sessions[0].Resumable || listed.Msg.Sessions[0].ResumeBlock != "" || listed.Msg.Sequence <= createdSeq {
		t.Fatalf("list = %+v, %v", listed, err)
	}
	if _, err = v.vendors.ResumeSession(t.Context(), connect.NewRequest(&vendorsv1.ResumeSessionRequest{CommandId: "resume-1", SessionId: sessionID, WorkspaceId: wsID})); err != nil {
		t.Fatalf("resume closed session = %v", err)
	}
	awaitVendorState(t, stream, sessionID, "ready")
	_, err = v.vendors.ResumeSession(t.Context(), connect.NewRequest(&vendorsv1.ResumeSessionRequest{CommandId: "resume-2", SessionId: sessionID, WorkspaceId: wsID}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.VendorSessionState)
	closed2, err := v.vendors.CloseSession(t.Context(), connect.NewRequest(&vendorsv1.CloseSessionRequest{CommandId: "close-2", SessionId: sessionID}))
	if err != nil || closed2.Msg.Status != vendorsv1.OperationStatus_OPERATION_STATUS_DONE {
		t.Fatalf("close-2 = %v, %v", closed2, err)
	}
	awaitVendorState(t, stream, sessionID, "closed")
}

// runTurns drives send, steer, interrupt, dedup and the /fugue: rule through
// the fake vendor.
func runTurns(t *testing.T, v *vendorHost, stream *connect.ServerStreamForClient[hostv1.SubscribeResponse], sessionID string) {
	t.Helper()
	if err := v.send(t, "send-1", sessionID, fakeHoldTurn); err != nil {
		t.Fatal(err)
	}
	awaitVendorState(t, stream, sessionID, "running")
	assertConnectCode(t, v.send(t, "send-1", sessionID, "a different prompt"), connect.CodeInvalidArgument, errcode.VendorCommandConflict)
	if err := v.send(t, "send-1", sessionID, fakeHoldTurn); err != nil {
		t.Fatalf("retry of the same send = %v, want the original result", err)
	}
	if _, err := v.vendors.Steer(t.Context(), connect.NewRequest(&vendorsv1.SteerRequest{CommandId: "steer-1", SessionId: sessionID, Text: "steer now"})); err != nil {
		t.Fatal(err)
	}
	awaitVendorState(t, stream, sessionID, "ready")
	assertConnectCode(t, v.send(t, "fugue-1", sessionID, "/fugue:team build it"), connect.CodeInvalidArgument, errcode.VendorUnknownCommand)
	assertConnectCode(t, v.send(t, "fugue-2", sessionID, "\n /fugue:team"), connect.CodeInvalidArgument, errcode.VendorCommandUnavailable)
	if err := v.send(t, "send-2", sessionID, fakeHoldTurn); err != nil {
		t.Fatal(err)
	}
	awaitVendorState(t, stream, sessionID, "running")
	interrupted, err := v.vendors.Interrupt(t.Context(), connect.NewRequest(&vendorsv1.InterruptRequest{CommandId: "interrupt-1", SessionId: sessionID}))
	if err != nil || interrupted.Msg.Status != vendorsv1.OperationStatus_OPERATION_STATUS_DONE {
		t.Fatalf("interrupt = %v, %v", interrupted, err)
	}
	awaitVendorState(t, stream, sessionID, "ready")
	_, err = v.vendors.Interrupt(t.Context(), connect.NewRequest(&vendorsv1.InterruptRequest{CommandId: "interrupt-2", SessionId: sessionID}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.VendorTurnNotActive)
}

// assertVendorCatchUp reconnects from the created event's cursor: the stream
// starts with the next event, not a snapshot, and misses no change.
func assertVendorCatchUp(t *testing.T, host hostv1connect.HostServiceClient, incarnation string, after uint64, sessionID string) {
	t.Helper()
	stream := subscribeVendorSessions(t, host, &hostv1.EventCursor{Topic: app.TopicVendorSessions, IncarnationId: incarnation, Sequence: after})
	first := recv(t, stream)
	event := first.GetEvent()
	if event == nil || event.Sequence != after+1 || event.Type != app.EventVendorSessionStateChanged {
		t.Fatalf("catch-up started with %+v, want the event after %d", first, after)
	}
	awaitVendorState(t, stream, sessionID, "closed")
}

func TestVendorRetrySameCommandIDReturnsTheSameSession(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	first := v.start(t, "start-dedup", wsID)
	retried := v.start(t, "start-dedup", wsID)
	if retried.SessionId != first.SessionId {
		t.Fatalf("retried start created session %q, want %q", retried.SessionId, first.SessionId)
	}
	_, err := v.vendors.StartSession(t.Context(), connect.NewRequest(&vendorsv1.StartSessionRequest{
		CommandId: "start-dedup", Vendor: vendorsv1.Vendor_VENDOR_CLAUDE, WorkspaceId: wsID, Profile: &vendorsv1.SessionProfile{Effort: "low"},
	}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.VendorCommandConflict)
	listed, err := v.vendors.ListSessions(t.Context(), connect.NewRequest(&vendorsv1.ListSessionsRequest{}))
	if err != nil || len(listed.Msg.Sessions) != 1 {
		t.Fatalf("list after retries = %+v, %v; want exactly one session", listed, err)
	}
}

type fixedHostResources struct {
	ramBytes uint64
	cores    int
}

func (f fixedHostResources) TotalMemoryBytes() (uint64, error) { return f.ramBytes, nil }
func (f fixedHostResources) CPUCores() int                     { return f.cores }

func TestVendorCapacityRejectsThirdStart(t *testing.T) {
	t.Parallel()
	v := startVendorHostWith(t, true, func(deps *app.HostDeps, _ string) {
		deps.HostResources = fixedHostResources{ramBytes: 4<<30 + 800<<20, cores: 4}
	})
	wsID := v.workspaceWithRoot(t, t.TempDir())
	v.start(t, "cap-1", wsID)
	v.start(t, "cap-2", wsID)
	_, err := v.vendors.StartSession(t.Context(), connect.NewRequest(&vendorsv1.StartSessionRequest{CommandId: "cap-3", Vendor: vendorsv1.Vendor_VENDOR_CLAUDE, WorkspaceId: wsID}))
	assertConnectCode(t, err, connect.CodeResourceExhausted, errcode.VendorCapacity)
	// The detail carries the counts the app words its refusal from: plain
	// numbers and a fixed scope, nothing else.
	var cerr *connect.Error
	if !errors.As(err, &cerr) {
		t.Fatalf("capacity refusal is %T, want a connect error", err)
	}
	val, derr := cerr.Details()[0].Value()
	if derr != nil {
		t.Fatal(derr)
	}
	detail, ok := val.(*hostv1.ErrorDetail)
	if !ok {
		t.Fatalf("detail is %T, want ErrorDetail", val)
	}
	if detail.GetRunningSessions() != 2 || detail.GetSessionLimit() != 2 || detail.GetSessionLimitScope() != app.CapacityScopeMachine {
		t.Fatalf("capacity detail = running %d limit %d scope %q, want 2 of 2 machine",
			detail.GetRunningSessions(), detail.GetSessionLimit(), detail.GetSessionLimitScope())
	}
}

func TestVendorTypedErrorsCarryNoClientValues(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	startWith := func(vendor vendorsv1.Vendor, root string, profile *vendorsv1.SessionProfile) error {
		_, err := v.vendors.StartSession(t.Context(), connect.NewRequest(&vendorsv1.StartSessionRequest{
			CommandId: "typed-" + root + profile.GetEffort() + profile.GetModel(), Vendor: vendor, WorkspaceId: wsID, RootName: root, Profile: profile,
		}))
		if err != nil {
			return fmt.Errorf("start: %w", err)
		}
		return nil
	}
	assertConnectCode(t, startWith(vendorsv1.Vendor_VENDOR_UNSPECIFIED, "", nil), connect.CodeFailedPrecondition, errcode.VendorUnsupported)
	_, err := v.vendors.ProbeVendors(t.Context(), connect.NewRequest(&vendorsv1.ProbeVendorsRequest{Vendors: []vendorsv1.Vendor{vendorsv1.Vendor_VENDOR_UNSPECIFIED}}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.VendorUnsupported)
	for _, profile := range []*vendorsv1.SessionProfile{{Effort: "turbo"}, {Model: "--dangerously-skip-permissions"}, {ResumeSessionId: "not-a-uuid"}} {
		startErr := startWith(vendorsv1.Vendor_VENDOR_CLAUDE, "", profile)
		assertConnectCode(t, startErr, connect.CodeInvalidArgument, errcode.VendorInvalidProfile)
		for _, value := range []string{profile.Effort, profile.Model, profile.ResumeSessionId} {
			if value != "" && strings.Contains(startErr.Error(), value) {
				t.Fatalf("error %q echoes the profile value", startErr)
			}
		}
	}
	err = startWith(vendorsv1.Vendor_VENDOR_CLAUDE, "elsewhere", nil)
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.WorkspaceRootInvalid)
	if strings.Contains(err.Error(), "elsewhere") || strings.Contains(err.Error(), string(filepath.Separator)) {
		t.Fatalf("root error %q names the root or a path", err)
	}
	assertConnectCode(t, v.send(t, "missing-1", "no-such-session", "hi"), connect.CodeNotFound, errcode.VendorSessionNotFound)
	assertConnectCode(t, v.send(t, "", "no-such-session", "hi"), connect.CodeInvalidArgument, errcode.InvalidArgument)
}

func TestVendorCwdInsideFugueHomeIsDenied(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	root := filepath.Join(t.TempDir(), "project")
	if err := os.Mkdir(root, 0o700); err != nil {
		t.Fatal(err)
	}
	wsID := v.workspaceWithRoot(t, root)
	// The root is swapped for a link into the Fugue home after it was
	// accepted: the root is re-checked before spawn and the vendor never runs.
	inside := filepath.Join(v.fugueHome, "inside")
	if err := os.MkdirAll(inside, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(root); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(inside, root); err != nil {
		t.Fatal(err)
	}
	_, err := v.vendors.StartSession(t.Context(), connect.NewRequest(&vendorsv1.StartSessionRequest{CommandId: "cwd-1", Vendor: vendorsv1.Vendor_VENDOR_CLAUDE, WorkspaceId: wsID}))
	assertConnectCode(t, err, connect.CodePermissionDenied, errcode.WorkspacePathDenied)
	if strings.Contains(err.Error(), v.fugueHome) {
		t.Fatalf("cwd error %q names a host path", err)
	}
}

func TestVendorStartWhileVaultLockedIsTyped(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, false)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	_, err := v.vendors.StartSession(t.Context(), connect.NewRequest(&vendorsv1.StartSessionRequest{CommandId: "locked-1", Vendor: vendorsv1.Vendor_VENDOR_CLAUDE, WorkspaceId: wsID}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.VendorVaultLocked)
}

func TestVendorNonLocalPrincipalIsDeniedOnRPCsAndTopic(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	v.srv.mu.Lock()
	for _, st := range v.srv.conns {
		st.mu.Lock()
		st.kind = app.ClientKind("session")
		st.mu.Unlock()
	}
	v.srv.mu.Unlock()
	_, err := v.vendors.ListSessions(t.Context(), connect.NewRequest(&vendorsv1.ListSessionsRequest{}))
	assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
	_, err = v.vendors.StartSession(t.Context(), connect.NewRequest(&vendorsv1.StartSessionRequest{CommandId: "denied-1", Vendor: vendorsv1.Vendor_VENDOR_CLAUDE}))
	assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
	stream := subscribeVendorSessions(t, v.host, nil)
	if stream.Receive() {
		t.Fatal("a non-local principal subscribed to vendor-sessions")
	}
	if connect.CodeOf(stream.Err()) != connect.CodePermissionDenied {
		t.Fatalf("vendor-sessions subscribe = %v, want permission_denied", stream.Err())
	}
}

func TestVendorAgyPromptStreamAndCancel(t *testing.T) {
	t.Parallel()
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	agyLink := filepath.Join(t.TempDir(), "agy")
	if sErr := os.Symlink(exe, agyLink); sErr != nil {
		t.Fatal(sErr)
	}
	v := startVendorHostWith(t, true, func(deps *app.HostDeps, _ string) {
		deps.AgyBinary = agyLink
	})
	wsID := v.workspaceWithRoot(t, t.TempDir())
	stream := subscribeVendorSessions(t, v.host, nil)
	started, err := v.vendors.StartSession(t.Context(), connect.NewRequest(&vendorsv1.StartSessionRequest{
		CommandId: "agy-host-start", Vendor: vendorsv1.Vendor_VENDOR_AGY, WorkspaceId: wsID,
	}))
	if err != nil {
		t.Fatal(err)
	}
	sid := started.Msg.Session.SessionId
	awaitVendorState(t, stream, sid, "ready")

	tStream, err := v.host.Subscribe(streamCtx(t), connect.NewRequest(&hostv1.SubscribeRequest{Topic: app.TopicTranscript + sid}))
	if err != nil {
		t.Fatal(err)
	}
	snapSeq := recv(t, tStream).GetSnapshot().GetSequence()
	if sErr := v.send(t, "agy-host-send-1", sid, "ping"); sErr != nil {
		t.Fatal(sErr)
	}
	awaitVendorState(t, stream, sid, "running")
	awaitVendorState(t, stream, sid, "ready")
	checkTranscriptItemEvent(t, tStream, checkTranscriptStateEvent(t, tStream, snapSeq))

	if sErr := v.send(t, "agy-host-send-2", sid, fakeHoldTurn); sErr != nil {
		t.Fatal(sErr)
	}
	awaitVendorState(t, stream, sid, "running")
	if _, iErr := v.vendors.Interrupt(t.Context(), connect.NewRequest(&vendorsv1.InterruptRequest{
		CommandId: "agy-host-int-1", SessionId: sid,
	})); iErr != nil {
		t.Fatal(iErr)
	}
	awaitVendorState(t, stream, sid, "ready")
	if _, cErr := v.vendors.CloseSession(t.Context(), connect.NewRequest(&vendorsv1.CloseSessionRequest{
		CommandId: "agy-host-close-1", SessionId: sid,
	})); cErr != nil {
		t.Fatal(cErr)
	}
	awaitVendorState(t, stream, sid, "closed")
}

func TestVendorSessionCarriesModelEffortAndRootName(t *testing.T) {
	t.Parallel()
	const (
		wantModel  = "fake-model"
		wantEffort = "high"
	)
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	started := v.start(t, "profile-fields-1", wsID)
	if started.Model != wantModel || started.Effort != wantEffort || started.RootName != workspaceTestMainRoot {
		t.Fatalf("StartSession session = %+v, want model=%s effort=%s root_name=%s", started, wantModel, wantEffort, workspaceTestMainRoot)
	}
	listRes, err := v.vendors.ListSessions(t.Context(), connect.NewRequest(&vendorsv1.ListSessionsRequest{}))
	if err != nil {
		t.Fatalf("ListSessions: %v", err)
	}
	if len(listRes.Msg.Sessions) != 1 {
		t.Fatalf("sessions = %+v, want 1", listRes.Msg.Sessions)
	}
	got := listRes.Msg.Sessions[0]
	if got.Model != wantModel || got.Effort != wantEffort || got.RootName != workspaceTestMainRoot {
		t.Fatalf("ListSessions[0] = %+v, want model=%s effort=%s root_name=%s", got, wantModel, wantEffort, workspaceTestMainRoot)
	}
	probeRes, err := v.vendors.ProbeVendors(t.Context(), connect.NewRequest(&vendorsv1.ProbeVendorsRequest{}))
	if err != nil {
		t.Fatalf("ProbeVendors: %v", err)
	}
	if len(probeRes.Msg.Probes) == 0 || !probeRes.Msg.Probes[0].GetCapability().GetEffort() {
		t.Fatalf("ProbeVendors claude capability = %+v, want effort=true", probeRes.Msg.Probes)
	}
}
