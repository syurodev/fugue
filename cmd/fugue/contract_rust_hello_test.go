package main

import (
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/testutil"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// The connection rules of HostService: hello, the lease it gives and status.

func helloCases() []contractCase {
	return []contractCase{
		{name: "hello of every client kind", run: runHelloKinds},
		{name: "a second hello on one connection", run: runHelloTwice, gaps: []contractGap{
			noDetails("second hello", "failed_precondition"),
		}},
		{name: "hello refusals", run: runHelloRefusals, gaps: helloRefusalGaps()},
		{name: "rpcs before hello", run: runBeforeHello, gaps: beforeHelloGaps()},
		{name: "status counts fall as a client leaves", run: runClientLeaves},
	}
}

// noDetails is the gap of every refusal but unsupported_version: the Go host
// attaches fugue.host.v1.ErrorDetail to each, fugue-hostd does not, so a
// client reads no public code from it.
func noDetails(step, code string) contractGap {
	return contractGap{step: step, field: fieldDetails, goWant: goDetail(code), rustWant: "[]"}
}

func goDetail(code string) string {
	return `[{"message":{"code":"` + code + `"},"type":"fugue.host.v1.ErrorDetail"}]`
}

// goRefusal and rustRefusal are a whole refusal of each host, for a step they
// answer differently and for a stream step.
func goRefusal(code, message string) string {
	return `{"code":"` + code + `","message":"` + message + `","details":` + goDetail(code) + `}`
}

func rustRefusal(code, message string) string {
	return `{"code":"` + code + `","message":"` + message + `","details":[]}`
}

// stepDetails is noDetails for a stream step, which is the whole refusal.
func stepDetails(step, code, message string) contractGap {
	return contractGap{step: step, goWant: goRefusal(code, message), rustWant: rustRefusal(code, message)}
}

func contractKinds() []hostv1.ClientKind {
	return []hostv1.ClientKind{
		hostv1.ClientKind_CLIENT_KIND_TUI, hostv1.ClientKind_CLIENT_KIND_CLI,
		hostv1.ClientKind_CLIENT_KIND_APP, hostv1.ClientKind_CLIENT_KIND_APP_BACKGROUND,
	}
}

func runHelloKinds(h *contractHost) {
	var last *contractConn
	for _, kind := range contractKinds() {
		last = h.join(kind)
	}
	contractCall(h, "status", last.host.HostStatus, &hostv1.HostStatusRequest{})
}

func runHelloTwice(h *contractHost) {
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	contractCall(h, "second hello", conn.host.Hello, helloAs(hostv1.ClientKind_CLIENT_KIND_CLI, "v1"))
	contractCall(h, "status", conn.host.HostStatus, &hostv1.HostStatusRequest{})
}

func runHelloRefusals(h *contractHost) {
	const cli = hostv1.ClientKind_CLIENT_KIND_CLI
	retried := h.connect()
	contractCall(h, "no client kind", retried.host.Hello, helloAs(hostv1.ClientKind_CLIENT_KIND_UNSPECIFIED, "v1"))
	contractCall(h, "a retry", retried.host.Hello, helloAs(cli, "v1"))
	for _, tc := range []struct {
		step string
		req  *hostv1.HelloRequest
	}{
		{"unknown client kind", helloAs(hostv1.ClientKind(99), "v1")},
		{"unsupported version", helloAs(cli, "v9")},
		{"no versions", helloAs(cli)},
		{"malformed version", helloAs(cli, "one")},
		{"65 versions", helloAs(cli, slices.Repeat([]string{"v1"}, 65)...)},
		{"hello over 64 KiB", &hostv1.HelloRequest{
			ClientName: strings.Repeat("a", 64<<10), ClientKind: cli, SupportedApiVersions: []string{"v1"},
		}},
	} {
		contractCall(h, tc.step, h.connect().host.Hello, tc.req)
	}
}

func helloRefusalGaps() []contractGap {
	const unsupported = "unsupported Host API version"
	return []contractGap{
		noDetails("no client kind", "invalid_argument"),
		noDetails("unknown client kind", "invalid_argument"),
		{step: "unsupported version", field: fieldMessage, goWant: `"the host supports v1"`, rustWant: `"` + unsupported + `"`},
		{step: "no versions", field: fieldMessage, goWant: `"the host supports v1"`, rustWant: `"` + unsupported + `"`},
		// fugue-hostd does not parse a version: one it does not serve is unsupported.
		{
			step:   "malformed version",
			goWant: goRefusal("invalid_argument", `an api version must be \"v\" followed by digits`),
			rustWant: `{"code":"failed_precondition","message":"` + unsupported + `","details":[{"type":"fugue.host.v1.ErrorDetail",` +
				`"message":{"code":"unsupported_version","supportedApiVersions":["v1"]}}]}`,
		},
		// fugue-hostd bounds the list and the request; the Go host does neither.
		{
			step: "65 versions", goWant: helloAccepted,
			rustWant: rustRefusal("invalid_argument", "supported_api_versions exceeds maximum length"),
		},
		{
			step: "hello over 64 KiB", goWant: helloAccepted,
			rustWant: rustRefusal("resource_exhausted", "request body size exceeds limit 65541"),
		},
	}
}

const helloAccepted = `{"message":{"apiVersion":"v1","hostVersion":"<version>"}}`

func runBeforeHello(h *contractHost) {
	conn := h.connect()
	contractCall(h, "status", conn.host.HostStatus, &hostv1.HostStatusRequest{})
	contractCall(h, "shutdown", conn.host.Shutdown, &hostv1.ShutdownRequest{CommandId: "early"})
	subscribed := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: hostTopic})
	h.record("subscribe", subscribed.next())
	slot := contractOpen(h, conn.host.AcquireHeavySlot, &hostv1.AcquireHeavySlotRequest{})
	h.record("heavy slot", slot.next())
}

func beforeHelloGaps() []contractGap {
	const denied, message = "permission_denied", "call hello before any other rpc"
	return []contractGap{
		noDetails("status", denied), noDetails("shutdown", denied),
		stepDetails("subscribe", denied, message), stepDetails("heavy slot", denied, message),
	}
}

func runClientLeaves(h *contractHost) {
	stays := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	leaves := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	contractCall(h, "two clients", stays.host.HostStatus, &hostv1.HostStatusRequest{})
	leaves.hc.CloseIdleConnections()
	testutil.Poll(h.t, "the lease of the client that left to drop", func() bool {
		res, err := stays.host.HostStatus(h.context(), statusRequest())
		h.bounded()
		return err == nil && res.Msg.GetClients().GetTotal() == 1
	})
	contractCall(h, "one client", stays.host.HostStatus, &hostv1.HostStatusRequest{})
}
