package main

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	interactionv1 "github.com/syurodev/fugue/pkg/pb/fugue/interaction/v1"
	memoryv1 "github.com/syurodev/fugue/pkg/pb/fugue/memory/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/memory/v1/memoryv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// The cards of writes made through the real fugue-mcp-bridge (FUG-657): the
// app allows one; the vendor cancels another while its card is open, which
// resets the stream; and it kills its bridge under a third, which closes the
// connection. Either takes the card away.

const (
	contractBridgeCard = "contract bridge card"
	bridgeCardAnswer   = "contract-bridge-card"
)

// The pipes the vendor waits at until the case saw what it saw to do next. Each
// word has its own: on a shared one, a writer the case had not closed yet lets
// the vendor's next wait through, and the bridge is killed before its card was
// looked at.
const (
	bridgeCancelPipe = "contract-bridge-cancel"
	bridgeGoOnPipe   = "contract-bridge-go-on"
	bridgeKillPipe   = "contract-bridge-kill"
)

func TestRustContractSessionCardThroughTheBridge(t *testing.T) {
	t.Parallel()
	testutil.BuildCore(t, filepath.Join("..", "..", "core"), "fugue-mcp-bridge", sessionBridgeVersion)
	runContractCase(t, probeRustHost, &contractCase{name: "a card through the bridge", seed: seedBridgeCard, run: runBridgeCard})
}

func seedBridgeCard(t *testing.T, dataDir string) {
	t.Helper()
	seedVendor(t, dataDir)
	for _, pipe := range []string{bridgeCancelPipe, bridgeGoOnPipe, bridgeKillPipe} {
		if err := syscall.Mkfifo(filepath.Join(filepath.Dir(dataDir), pipe), 0o600); err != nil {
			t.Fatal(err)
		}
	}
}

// probeBridgeCard is the vendor's side.
func probeBridgeCard() {
	publish(bridgeCardAnswer, strings.Join(writeThroughBridge(), "\n"))
}

func writeThroughBridge() []string {
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	defer cancel()
	command, args, ok := fugueServerOf(os.Args)
	if !ok {
		return []string{"no bridge was handed over"}
	}
	bridge, _, ok := startVendorBridge(ctx, command, args)
	if !ok {
		return []string{"the bridge did not start"}
	}
	write := func(label string) string {
		return toolCallOf(memoryWriteTool, `{"op":"add","kind":"note","label":"`+label+`","summary":"s"}`)
	}
	allowed := bridge.ask(2, write("allowed"))
	if !bridge.request(3, write("cancelled")) {
		return []string{"the bridge closed its input"}
	}
	if !toldByCase(bridgeCancelPipe) {
		return []string{"the case did not say to cancel"}
	}
	bridge.tell(`{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":3}}`)
	// The next write opens a card of its own: not before the case saw this one gone.
	if !toldByCase(bridgeGoOnPipe) {
		return []string{"the case did not say to go on"}
	}
	after := bridge.ask(4, toolCallOf(memoryOverviewTool, "{}"))
	if !bridge.request(5, write("orphaned")) || !toldByCase(bridgeKillPipe) {
		return []string{"the case did not say to kill the bridge"}
	}
	// A process of the vendor's own; how it ended says nothing.
	if bridge.cmd.Process.Kill() != nil {
		return []string{"the bridge could not be killed"}
	}
	if bridge.cmd.Wait() == nil {
		return []string{"the bridge outlived the kill"}
	}
	return []string{
		"allowed: " + strconv.FormatBool(!allowed.Result.IsError && strings.Contains(allowed.text(), "revision=1")),
		"after the cancel: " + strconv.FormatBool(strings.Contains(after.text(), "allowed")),
	}
}

// toldByCase waits for the case: opening a pipe to read waits for its writer.
func toldByCase(word string) bool {
	pipe, err := os.Open(besideWorkspace(word))
	return err == nil && pipe.Close() == nil
}

// bridgeCards is the app's side: the cards of the writes, one at a time.
type bridgeCards struct{ *memoryRig }

// news is the next event of the interaction topic, its payload decoded.
func (c bridgeCards) news() string {
	c.h.t.Helper()
	var item struct {
		Message struct {
			Event struct {
				Payload []byte `json:"payload"`
			} `json:"event"`
		} `json:"message"`
	}
	raw, err := json.Marshal(c.topic.next())
	if err == nil {
		err = json.Unmarshal(raw, &item)
	}
	if err != nil {
		c.h.t.Fatalf("an event of the topic: %v", err)
	}
	return string(item.Message.Event.Payload)
}

func (c bridgeCards) pending() []*interactionv1.PendingRequest {
	c.h.t.Helper()
	res, err := c.client.ListPending(c.h.context(), connect.NewRequest(&interactionv1.ListPendingRequest{}))
	if err != nil {
		c.h.t.Fatalf("ListPending: %v", err)
	}
	return res.Msg.GetRequests()
}

// card waits for the card of the write of label.
func (c bridgeCards) card(label string) string {
	c.h.t.Helper()
	asked := c.news()
	listed := c.pending()
	if len(listed) != 1 || !strings.Contains(listed[0].GetCard().GetPreview().GetText(), `"label": "`+label+`"`) {
		c.h.t.Fatalf("no card of %s after the event %s: %v", label, asked, listed)
	}
	return listed[0].GetRequestId()
}

func (c bridgeCards) allow(requestID string) {
	c.h.t.Helper()
	status, err := c.conn.host.HostStatus(c.h.context(), connect.NewRequest(&hostv1.HostStatusRequest{}))
	if err != nil {
		c.h.t.Fatalf("status: %v", err)
	}
	contractCall(c.h, "allow", c.client.Answer,
		answerTo("card-allow", status.Msg.GetIncarnationId(), requestID, "allowed_once", ""))
	c.news()
}

// release lets the vendor, which waits, do what it does next.
func (c bridgeCards) release(word string) {
	h := c.h
	h.t.Helper()
	testutil.Poll(h.t, "the vendor to wait for the word", func() bool {
		h.bounded()
		// Without a reader yet, this fails at once instead of waiting.
		f, err := os.OpenFile(filepath.Clean(filepath.Join(filepath.Dir(h.dataDir), word)), os.O_WRONLY|syscall.O_NONBLOCK, 0)
		return err == nil && f.Close() == nil
	})
}

// ends lets the vendor end the call of the open card and waits for its end.
func (c bridgeCards) ends(word, label string) {
	h := c.h
	h.t.Helper()
	c.release(word)
	if ended := c.news(); !strings.Contains(ended, `"outcome":"cancelled"`) {
		h.t.Fatalf("the card of %s ended as %s", label, ended)
	}
	if left := c.pending(); len(left) != 0 {
		h.t.Fatalf("still listed after the end of %s: %v", label, left)
	}
}

// written is the labels of the entries of the workspace.
func (c bridgeCards) written() []string {
	c.h.t.Helper()
	listed, err := memoryv1connect.NewMemoryServiceClient(c.conn.hc, probeBaseURL).
		ListEntries(c.h.context(), connect.NewRequest(&memoryv1.ListEntriesRequest{WorkspaceId: contractWorkspace}))
	if err != nil {
		c.h.t.Fatalf("ListEntries: %v", err)
	}
	labels := make([]string, 0, len(listed.Msg.GetEntries()))
	for _, entry := range listed.Msg.GetEntries() {
		labels = append(labels, entry.GetLabel())
	}
	return labels
}

func runBridgeCard(h *contractHost) {
	c := bridgeCards{&memoryRig{approvalRig: newApprovalRig(h)}}
	c.mode("ask")
	contractCall(h, "send", c.vendors.Send, &vendorsv1.SendRequest{CommandId: "card-send", SessionId: c.session, Text: contractBridgeCard})
	c.allow(c.card("allowed"))
	c.card("cancelled")
	c.ends(bridgeCancelPipe, "cancelled")
	c.release(bridgeGoOnPipe)
	c.card("orphaned")
	c.ends(bridgeKillPipe, "orphaned")
	testutil.Poll(h.t, "the vendor to have written", func() bool {
		h.bounded()
		raw, err := os.ReadFile(filepath.Join(filepath.Dir(h.dataDir), bridgeCardAnswer))
		return err == nil && strings.HasSuffix(string(raw), "\n")
	})
	if got, want := h.vendorAnswer(bridgeCardAnswer), "allowed: true\nafter the cancel: true"; got != want {
		h.t.Fatalf("the vendor saw %q, want %q", got, want)
	}
	if got := c.written(); !slices.Equal(got, []string{"allowed"}) {
		h.t.Fatalf("the entries are %q", got)
	}
	h.awaitState(c.vendors, "ready")
}
