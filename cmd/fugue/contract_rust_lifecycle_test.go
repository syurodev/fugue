package main

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"hash/fnv"
	"io/fs"
	"os"
	"path/filepath"
	"strings"

	"connectrpc.com/connect"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// Shutdown over the API, heavy slots, and what a host keeps on disk.

// oneHeavySlot gives both hosts one slot: left alone each takes a slot per four
// processors of the machine.
const oneHeavySlot = "[host]\nheavy_commands = 1\n"

// shutdown calls Shutdown. A host that accepts it ends by itself.
func (h *contractHost) shutdown(conn *contractConn, req *hostv1.ShutdownRequest) {
	h.t.Helper()
	if contractCall(h, stepShutdown, conn.host.Shutdown, req) != nil {
		h.stopping = true
	}
}

// exit waits for the host to end and records its exit code and what it left.
func (h *contractHost) exit() {
	h.t.Helper()
	code := exitCodeOf(h.t, h.proc)
	h.ended = true
	h.record("exit", map[string]any{fieldCode: code})
	h.record(stepExitFiles, h.files())
}

// files is the data directory: each entry and its mode.
func (h *contractHost) files() map[string]any {
	h.t.Helper()
	out := map[string]any{}
	err := filepath.WalkDir(h.dataDir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || path == h.dataDir {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return fmt.Errorf("stat %s: %w", entry.Name(), err)
		}
		out[strings.TrimPrefix(path, h.dataDir+string(os.PathSeparator))] = info.Mode().String()
		return nil
	})
	if err != nil {
		h.t.Fatalf("list the data directory: %v", err)
	}
	return out
}

const stepExitFiles = "exit files"

// hostdBackups is the gap of the copy fugue-hostd takes of a database another
// host wrote last, here the Go one that made the template.
func hostdBackups(step string, more ...contractGap) []contractGap {
	const copied = "backups/pre-rust-000001-template-1"
	return append([]contractGap{
		{step: step, field: "backups", goWant: absent, rustWant: privateDir},
		{step: step, field: "backups/rust-hosts", goWant: absent, rustWant: privateFile},
		{step: step, field: copied, goWant: absent, rustWant: privateDir},
		{step: step, field: copied + "/fugue.db", goWant: absent, rustWant: privateFile},
	}, more...)
}

// hostdLog is the gap of the write-ahead log and its shared memory, which
// fugue-hostd has beside its database while it runs and leaves when it is made
// to exit at once. A clean stop leaves neither, which the other cases hold it
// to.
func hostdLog(step string) []contractGap {
	return []contractGap{
		{step: step, field: "fugue.db-shm", goWant: absent, rustWant: privateFile},
		{step: step, field: "fugue.db-wal", goWant: absent, rustWant: privateFile},
	}
}

const privateDir, privateFile = `"drwx------"`, `"-rw-------"`

// The step of a Shutdown call and the command id of a drain.
const stepShutdown, drainCommand = "shutdown", "contract-shutdown"

func lifecycleCases() []contractCase {
	return append([]contractCase{
		{name: "shutdown drains", hostConfig: oneHeavySlot, run: runShutdownDrain, gaps: hostdBackups(stepExitFiles)},
		{name: "forced shutdown", run: runShutdownForce, gaps: hostdBackups(stepExitFiles)},
		{name: "discovery files of a running host", run: runDiscovery, gaps: hostdBackups("files", hostdLog("files")...)},
		// Each host names the socket it moves out of a deep data directory by
		// a hash of its own: Go by SHA-256, fugue-hostd by FNV-1a.
		{name: "socket of a data directory too deep for sun_path", deepDataDir: true, run: runDeepDataDir, gaps: []contractGap{
			{step: "socket", field: columnName, goWant: `"SHA-256 of the data directory"`, rustWant: `"FNV-1a of the data directory"`},
		}},
	}, commandIDCases()...)
}

// commandIDCases pin that fugue-hostd bounds the command id of Shutdown; the Go
// host takes any that is not empty.
func commandIDCases() []contractCase {
	cases := make([]contractCase, 0, 3)
	for _, id := range []struct{ name, value, refusal string }{
		{"of blanks", "   ", "command_id is required"},
	} {
		cases = append(cases, contractCase{name: "shutdown with a command id " + id.name, run: runShutdownID(id.value), gaps: []contractGap{
			{step: "shutdown", goWant: `{"message":{}}`, rustWant: goRefusal("invalid_argument", id.refusal)},
		}})
	}
	return cases
}

func runShutdownDrain(h *contractHost) {
	control := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	holder := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	waiter := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	held := contractOpen(h, holder.host.AcquireHeavySlot, &hostv1.AcquireHeavySlotRequest{})
	h.record("held slot", held.next())
	queued := contractOpen(h, waiter.host.AcquireHeavySlot, &hostv1.AcquireHeavySlotRequest{})
	h.record("queued slot", queued.unprompted())
	events := contractOpen(h, control.host.Subscribe, &hostv1.SubscribeRequest{Topic: hostTopic})
	h.record("subscription", events.next())
	h.shutdown(control, &hostv1.ShutdownRequest{CommandId: drainCommand})
	h.record("held slot after shutdown", held.rest())
	h.record("queued slot after shutdown", queued.rest())
	h.record("subscription after shutdown", events.rest())
	h.exit()
}

func runShutdownForce(h *contractHost) {
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	// The Go host's forced drain closes the connections at once and may beat
	// its own reply, so that reply is checked per host and not compared.
	_, err := conn.host.Shutdown(h.context(), connect.NewRequest(&hostv1.ShutdownRequest{CommandId: "contract-force", Force: true}))
	h.bounded()
	if err != nil && connect.CodeOf(err) != connect.CodeUnavailable {
		h.t.Fatalf("forced shutdown of the %s host: %v", h.kind, err)
	}
	h.stopping = true
	h.exit()
}

func runShutdownID(id string) func(*contractHost) {
	return func(h *contractHost) {
		conn := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
		h.shutdown(conn, &hostv1.ShutdownRequest{CommandId: id})
	}
}

func runDiscovery(h *contractHost) {
	raw, err := os.ReadFile(filepath.Join(h.dataDir, "host.json"))
	if err != nil {
		h.t.Fatalf("read host.json: %v", err)
	}
	var record map[string]any
	unmarshalInto(h.t, raw, &record)
	h.record("host.json", record)
	h.record("files", h.files())
}

func runDeepDataDir(h *contractHost) {
	sum := sha256.Sum256([]byte(h.dataDir))
	fast := fnv.New64a()
	if _, err := fast.Write([]byte(h.dataDir)); err != nil {
		h.t.Fatalf("hash the data directory: %v", err)
	}
	name := "another"
	switch filepath.Base(h.socket) {
	case "fugue-" + hex.EncodeToString(sum[:])[:12] + ".sock":
		name = "SHA-256 of the data directory"
	case "fugue-" + fmt.Sprintf("%016x", fast.Sum64())[:12] + ".sock":
		name = "FNV-1a of the data directory"
	}
	h.record("socket", map[string]any{
		"under the runtime directory": filepath.Dir(h.socket) == filepath.Join(h.scratch.runtimeDir, "fugue"),
		columnName:                    name,
	})
	h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
}

func heavySlotCases() []contractCase {
	return []contractCase{
		{name: "heavy slots follow the host config", hostConfig: "[host]\nheavy_commands = 2\n", run: runHeavyContention(2)},
	}
}

// runHeavyContention asks for two slots at once; slots is how many the hosts
// have under the case's config.
func runHeavyContention(slots int) func(*contractHost) {
	return func(h *contractHost) { contendHeavy(h, slots > 1) }
}

// contendHeavy awaits the second grant when it is due, and otherwise watches
// that the request waits.
func contendHeavy(h *contractHost, secondIsDue bool) {
	first := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	second := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	held := contractOpen(h, first.host.AcquireHeavySlot, &hostv1.AcquireHeavySlotRequest{})
	h.record("first", held.next())
	queued := contractOpen(h, second.host.AcquireHeavySlot, &hostv1.AcquireHeavySlotRequest{})
	var before any
	if secondIsDue {
		before = queued.next()
	} else {
		before = queued.unprompted()
	}
	h.record("second while the first holds", before)
	held.cancel()
	if before == "waiting" {
		h.record("second after the release", queued.next())
	} else {
		h.record("second after the release", "not asked")
	}
}
