package main

import (
	"fmt"
	"strconv"
	"strings"

	appstatev1 "github.com/syurodev/fugue/pkg/pb/fugue/appstate/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/appstate/v1/appstatev1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// AppStateService and the durable appstate topic.

const (
	appstateTopic         = "appstate"
	stepAppStateSubscribe = "subscribe"
)

const (
	windowOne = "0198f000-0000-7000-8000-000000000001"
	windowTwo = "0198f000-0000-7000-8000-000000000002"
)

func appstateCases() []contractCase {
	return []contractCase{
		{name: "the app state", run: runAppState},
		{name: "the most saved windows", run: runMostWindows},
		{name: "app state calls a client may not make", run: runAppStateRefused, gaps: appStateTopicGaps()},
		{name: "a document nested as deep as is read", run: runDeepDocument},
	}
}

// appStateTopicGaps: the Go host refuses a client that is not the app on every
// method, and still gives it every saved document on the topic. This one does not.
func appStateTopicGaps() []contractGap {
	return []contractGap{{
		step:   stepAppStateSubscribe,
		goWant: `{"message":{"snapshot":{"incarnationId":"<incarnation:1>","state":{"json":{"windows":[]}}}}}`,
		rustWant: `{"code":"permission_denied","details":[{"message":{"code":"permission_denied"},` +
			`"type":"fugue.host.v1.ErrorDetail"}],"message":"the topic is not available to this principal"}`,
	}}
}

func runAppState(h *contractHost) {
	h.values.workspaces = true
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	client := appstatev1connect.NewAppStateServiceClient(conn.hc, probeBaseURL)
	events := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: appstateTopic})
	h.record("topic", events.next())
	contractCall(h, "windows", client.ListWindows, &appstatev1.ListWindowsRequest{})
	contractCall(h, "preferences", client.GetPreferences, &appstatev1.GetPreferencesRequest{})
	putWindows(h, client)
	h.record("window put", events.next())
	h.record("window put again", events.next())
	h.record("second window put", events.next())
	contractCall(h, "delete an old revision", client.DeleteWindow,
		&appstatev1.DeleteWindowRequest{CommandId: "d0", WindowId: windowTwo, ExpectedRevision: 9})
	remove := &appstatev1.DeleteWindowRequest{CommandId: "d1", WindowId: windowTwo, ExpectedRevision: 1}
	contractCall(h, "delete", client.DeleteWindow, remove)
	contractCall(h, "the same delete again", client.DeleteWindow, remove)
	h.record("window deleted", events.next())
	contractCall(h, "delete a missing window", client.DeleteWindow,
		&appstatev1.DeleteWindowRequest{CommandId: "d2", WindowId: windowTwo, ExpectedRevision: 1})
	putPreferences(h, client)
	h.record("preferences put", events.next())
	contractCall(h, "windows after", client.ListWindows, &appstatev1.ListWindowsRequest{})
	contractCall(h, "preferences after", client.GetPreferences, &appstatev1.GetPreferencesRequest{})

	late := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: appstateTopic})
	h.record("snapshot", late.next())
	status := contractCall(h, "status", conn.host.HostStatus, &hostv1.HostStatusRequest{})
	resumed := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{
		Topic: appstateTopic, Cursor: &hostv1.EventCursor{Topic: appstateTopic, IncarnationId: status.GetIncarnationId(), Sequence: 3},
	})
	h.record("after the cursor", resumed.next())
	h.record("and next", resumed.next())
}

// runMostWindows saves windows until one more is refused.
func runMostWindows(h *contractHost) {
	h.values.workspaces = true
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	client := appstatev1connect.NewAppStateServiceClient(conn.hc, probeBaseURL)
	for i := range 17 {
		n := strconv.Itoa(i)
		contractCall(h, "put "+n, client.PutWindow, &appstatev1.PutWindowRequest{
			CommandId: "c" + n, WindowId: fmt.Sprintf("0198f000-0000-7000-8000-%012d", i), Layout: []byte(`{"schema_version":1}`),
		})
	}
}

// runDeepDocument saves a document at the most levels Go's decoder reads, and one past it.
func runDeepDocument(h *contractHost) {
	h.values.workspaces = true
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	client := appstatev1connect.NewAppStateServiceClient(conn.hc, probeBaseURL)
	// The document itself is one of the 10,000 levels.
	for _, tc := range []struct {
		step, command string
		levels        int
	}{{"put at the limit", "c1", 9999}, {"put past the limit", "c2", 10000}} {
		layout := `{"schema_version":1,"slots":` + strings.Repeat("[", tc.levels) + strings.Repeat("]", tc.levels) + "}"
		response := contractCall(h, tc.step, client.PutWindow,
			&appstatev1.PutWindowRequest{CommandId: tc.command, WindowId: windowOne, Layout: []byte(layout)})
		h.record(tc.step+" revision", response.GetRevision())
	}
}

func putWindows(h *contractHost, client appstatev1connect.AppStateServiceClient) {
	h.t.Helper()
	put := func(step, command, window string, revision uint64, layout string) {
		contractCall(h, step, client.PutWindow, &appstatev1.PutWindowRequest{
			CommandId: command, WindowId: window, ExpectedRevision: revision, Layout: []byte(layout),
		})
	}
	layout := `{ "schema_version": 1, "title": "<a&b>" }`
	put("put with no command", "", windowOne, 0, layout)
	put("put to a wrong window", "c0", "window", 0, layout)
	put("put no object", "c0", windowOne, 0, `[]`)
	put("put with no schema version", "c0", windowOne, 0, `{}`)
	put("put", "c1", windowOne, 0, layout)
	put("the same put again", "c1", windowOne, 0, layout)
	put("the command for another put", "c1", windowOne, 1, layout)
	put("put over an old revision", "c2", windowOne, 0, layout)
	put("put again", "c3", windowOne, 1, `{"schema_version":2}`)
	put("put a second window", "c4", windowTwo, 0, layout)
}

func putPreferences(h *contractHost, client appstatev1connect.AppStateServiceClient) {
	h.t.Helper()
	put := &appstatev1.PutPreferencesRequest{CommandId: "p1", Preferences: []byte(`{"schema_version":1,"theme":"dark"}`)}
	contractCall(h, "put preferences", client.PutPreferences, put)
	contractCall(h, "the same preferences again", client.PutPreferences, put)
	contractCall(h, "put preferences over an old revision", client.PutPreferences,
		&appstatev1.PutPreferencesRequest{CommandId: "p2", Preferences: put.GetPreferences()})
}

func runAppStateRefused(h *contractHost) {
	h.values.workspaces = true
	unhelloed := appstatev1connect.NewAppStateServiceClient(h.connect().hc, probeBaseURL)
	contractCall(h, "windows before hello", unhelloed.ListWindows, &appstatev1.ListWindowsRequest{})
	cli := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	client := appstatev1connect.NewAppStateServiceClient(cli.hc, probeBaseURL)
	contractCall(h, "windows", client.ListWindows, &appstatev1.ListWindowsRequest{})
	contractCall(h, "put", client.PutWindow, &appstatev1.PutWindowRequest{CommandId: "c", WindowId: windowOne})
	contractCall(h, "preferences", client.GetPreferences, &appstatev1.GetPreferencesRequest{})
	stream := contractOpen(h, cli.host.Subscribe, &hostv1.SubscribeRequest{Topic: appstateTopic})
	h.record(stepAppStateSubscribe, stream.next())
	stream.cancel()
}
