package main

import (
	"errors"
	"strings"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
)

// pkg/client, the Go client the CLI ships, against each host, and a request in
// the JSON encoding.

func clientCases() []contractCase {
	return []contractCase{
		{name: "pkg/client through a drain", run: runPkgClient, gaps: hostdBackups(stepExitFiles)},
		{name: "an oversize hello in JSON", run: runOversizeJSON, gaps: []contractGap{{
			step: "oversize hello", goWant: `{"message":{"apiVersion":"v1","hostVersion":"<version>"}}`,
			rustWant: bareRefusal("resource_exhausted", "request body size exceeds limit 65541"),
		}}},
	}
}

func clientParams(versions ...string) client.Params {
	return client.Params{Kind: client.KindCLI, Name: "contract-test", Version: "0.0.0", APIVersions: versions}
}

func (h *contractHost) dial() *client.Client {
	h.t.Helper()
	c, err := client.DialTrusted(h.context(), h.socket, clientParams("v1"))
	if err != nil {
		h.t.Fatalf("dial the %s host: %v", h.kind, err)
	}
	h.t.Cleanup(c.Close)
	return c
}

func runPkgClient(h *contractHost) {
	_, err := client.DialTrusted(h.context(), h.socket, clientParams("v99"))
	var mismatch *client.VersionMismatchError
	if !errors.As(err, &mismatch) {
		h.t.Fatalf("the %s host: %v, want a version mismatch", h.kind, err)
	}
	h.record("version mismatch", map[string]any{"versions": mismatch.HostAPIVersions})

	c := h.dial()
	stream, err := c.Subscribe(h.context(), hostTopic, nil)
	if err != nil {
		h.t.Fatalf("subscribe: %v", err)
	}
	defer contractCloseQuietly(stream)
	if _, err = stream.Recv(); err != nil {
		h.t.Fatalf("first message of the %s host: %v", h.kind, err)
	}
	lease, err := c.AcquireHeavySlot(h.context())
	if err != nil {
		h.t.Fatalf("heavy slot of the %s host: %v", h.kind, err)
	}
	defer lease.Release()
	if err = h.dial().Shutdown(h.context(), "contract-client"); err != nil {
		h.t.Fatalf("shut the %s host down: %v", h.kind, err)
	}
	h.stopping = true
	for err == nil {
		_, err = stream.Recv()
	}
	h.bounded()
	h.record("stream ended cleanly", errors.Is(err, client.ErrStreamEnded))
	lost := lease.Wait()
	h.bounded()
	h.record("slot lost as disconnected", errors.Is(lost, client.ErrDisconnected))
	h.exit()
}

func runOversizeJSON(h *contractHost) {
	conn := h.connect()
	inJSON := hostv1connect.NewHostServiceClient(conn.hc, probeBaseURL, connect.WithProtoJSON())
	hello := helloAs(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")
	hello.ClientName = strings.Repeat("n", 70_000)
	contractCall(h, "oversize hello", inJSON.Hello, hello)
}
