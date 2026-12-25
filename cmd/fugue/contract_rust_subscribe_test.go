package main

import (
	"strings"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// Subscribe on HostService. fugue-hostd has no event hub yet: every topic it is
// asked for answers with an empty snapshot and no event, so each of these pins
// what a service ticket has to close.
//
// TODO(FUG-620): fugue-hostd accepts unknown and foreign topics where the Go
// host refuses; it is fail-open and these gaps pin it until it is closed.

const hostTopic = "host"

// stepFirst is the first message of a stream.
const stepFirst = "first"

// What fugue-hostd answers to every subscribe it accepts, and then on a drain.
const (
	emptySnapshot = `{"message":{"snapshot":{"incarnationId":"<incarnation:1>"}}}`
	bareEnd       = `[{"message":{"end":{}}},{"end":"clean"}]`
)

func subscribeCases() []contractCase {
	return []contractCase{
		{name: "the host topic until the host drains", run: runHostTopic, gaps: []contractGap{
			{step: stepFirst, goWant: goHostSnapshot, rustWant: emptySnapshot},
			{step: "rest", goWant: goHostRest, rustWant: bareEnd},
		}},
		{name: "the interaction topic until the host drains", run: runInteractionTopic, gaps: []contractGap{
			{step: stepFirst, goWant: goInteractionFirst, rustWant: emptySnapshot},
		}},
		{name: "a subscribe that resumes from a cursor", run: runCursor, gaps: []contractGap{
			// The Go host replays what the cursor has not seen.
			{step: stepFirst, rustWant: emptySnapshot, goWant: `{"message":{"event":{"sequence":"1","type":"host.clients",` +
				`"payload":{"json":{"clients":` + oneApp + `,"draining":false}}}}}`},
		}},
		{name: "subscribe refusals", run: runSubscribeRefusals, gaps: []contractGap{
			{step: "unknown topic", goWant: topicDenied, rustWant: emptySnapshot},
			{step: "empty topic", goWant: topicDenied, rustWant: rustRefusal("invalid_argument", "topic is required")},
			{
				step: "cursor of another topic", rustWant: emptySnapshot,
				goWant: goRefusal("invalid_argument", "the cursor names a different topic"),
			},
			{
				step: "topic over 128 bytes", goWant: topicDenied,
				rustWant: rustRefusal("invalid_argument", "topic exceeds maximum length"),
			},
		}},
	}
}

const (
	oneApp         = `{"App":1,"AppBackground":0,"CLI":0,"TUI":0,"Total":1}`
	goHostSnapshot = `{"message":{"snapshot":{"incarnationId":"<incarnation:1>","sequence":"1",` +
		`"state":{"json":{"clients":` + oneApp + `,"draining":false}}}}}`
	goHostRest = `[{"message":{"event":{"sequence":"2","type":"host.clients",` +
		`"payload":{"json":{"clients":{"App":1,"AppBackground":0,"CLI":1,"TUI":0,"Total":2},"draining":false}}}}},` +
		`{"message":{"event":{"sequence":"3","type":"host.draining","payload":{"json":{"reason":"shutdown"}}}}},` +
		`{"message":{"end":{}}},{"end":"clean"}]`
)

const goInteractionFirst = `{"message":{"snapshot":{"incarnationId":"<incarnation:1>","state":{"json":[]}}}}`

// topicDenied is the Go host's answer to a topic it does not serve.
const topicDenied = `{"code":"permission_denied","message":"the topic is not available to this principal",` +
	`"details":[{"type":"fugue.host.v1.ErrorDetail","message":{"code":"permission_denied"}}]}`

func runHostTopic(h *contractHost) {
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	// The snapshot must name the incarnation the status names.
	contractCall(h, "status", conn.host.HostStatus, &hostv1.HostStatusRequest{})
	stream := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: hostTopic})
	h.record(stepFirst, stream.next())
	h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	h.shutdown(conn, &hostv1.ShutdownRequest{CommandId: drainCommand})
	h.record("rest", stream.rest())
}

func runInteractionTopic(h *contractHost) {
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	contractCall(h, "status", conn.host.HostStatus, &hostv1.HostStatusRequest{})
	stream := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: "interaction"})
	h.record(stepFirst, stream.next())
	h.shutdown(conn, &hostv1.ShutdownRequest{CommandId: drainCommand})
	h.record("rest", stream.rest())
}

func runCursor(h *contractHost) {
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	status := contractCall(h, "status", conn.host.HostStatus, &hostv1.HostStatusRequest{})
	stream := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{
		Topic: hostTopic, Cursor: &hostv1.EventCursor{Topic: hostTopic, IncarnationId: status.GetIncarnationId()},
	})
	h.record(stepFirst, stream.next())
}

func runSubscribeRefusals(h *contractHost) {
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	for _, tc := range []struct {
		step string
		req  *hostv1.SubscribeRequest
	}{
		{"unknown topic", &hostv1.SubscribeRequest{Topic: "no.such.topic"}},
		{"empty topic", &hostv1.SubscribeRequest{}},
		{"cursor of another topic", &hostv1.SubscribeRequest{Topic: hostTopic, Cursor: &hostv1.EventCursor{Topic: "other"}}},
		{"topic over 128 bytes", &hostv1.SubscribeRequest{Topic: strings.Repeat("t", 129)}},
	} {
		stream := contractOpen(h, conn.host.Subscribe, tc.req)
		h.record(tc.step, stream.next())
		stream.cancel()
	}
}
