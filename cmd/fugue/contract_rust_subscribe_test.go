package main

import (
	"strings"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// HostService.Subscribe: what a topic shows and which subscribes are refused.

const (
	hostTopic        = "host"
	interactionTopic = "interaction"
)

// stepFirst is the first message of a stream.
const stepFirst = "first"

func subscribeCases() []contractCase {
	return []contractCase{
		{name: "the host topic until the host drains", run: runHostTopic},
		{name: "the interaction topic until the host drains", run: runInteractionTopic},
		{name: "a subscribe that resumes from a cursor", run: runCursor},
		{name: "a subscribe that resumes with nothing missed", run: runCursorAtEnd},
		{name: "subscribe refusals", run: runSubscribeRefusals},
	}
}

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
	stream := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: interactionTopic})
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

// runCursorAtEnd resumes at the newest sequence: the stream opens with nothing to send and the
// next event is the first message.
func runCursorAtEnd(h *contractHost) {
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	status := contractCall(h, "status", conn.host.HostStatus, &hostv1.HostStatusRequest{})
	stream := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{
		Topic: hostTopic, Cursor: &hostv1.EventCursor{Topic: hostTopic, IncarnationId: status.GetIncarnationId(), Sequence: 1},
	})
	h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	h.record(stepFirst, stream.next())
	h.shutdown(conn, &hostv1.ShutdownRequest{CommandId: drainCommand})
	h.record("rest", stream.rest())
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
