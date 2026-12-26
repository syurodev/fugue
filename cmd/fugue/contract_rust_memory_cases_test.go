package main

import (
	"slices"
	"strconv"
	"strings"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	memoryv1 "github.com/syurodev/fugue/pkg/pb/fugue/memory/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/memory/v1/memoryv1connect"
)

// fugue.memory.v1 and the memory topic: what is read, searched and written, who
// is refused what, and an import from preview to apply (FUG-627).

const (
	memoryTopic = "memory"
	wordVault   = "vault"
	wordThe     = "the"
	overLimit   = "a request over its limit"
)

// answered fails the case when a call that must work was refused: two hosts
// that refuse it alike would agree.
func answered[T any](h *contractHost, res *T) *T {
	h.t.Helper()
	if res == nil {
		h.t.Fatalf("the %s host refused: %v", h.kind, h.seen[len(h.seen)-1].Value)
	}
	return res
}

func memoryCases() []contractCase {
	return []contractCase{
		{name: "memory is listed, searched and read", seed: seedMemory, run: runMemoryReads},
		{name: "memory is written, verified and restored", seed: seedMemory, run: runMemoryWrites},
		{name: "memory writes are refused", seed: seedMemory, run: runMemoryRefusals, gaps: []contractGap{{
			// Each transport words its own limit.
			step: overLimit, field: fieldMessage,
			goWant:   `"message size 262204 is larger than configured max 262144"`,
			rustWant: `"request body size exceeds limit 262149"`,
		}}},
		{name: "a memory import is previewed and applied", seed: seedMemory, run: runMemoryImport},
	}
}

func (h *contractHost) memoryClient(kind hostv1.ClientKind) (*contractConn, memoryv1connect.MemoryServiceClient) {
	h.t.Helper()
	conn := h.join(kind)
	return conn, memoryv1connect.NewMemoryServiceClient(conn.hc, probeBaseURL)
}

// memorySecret has a shape the scanners know. It is made here so that no file
// holds one.
func memorySecret() string { return "ghp_" + strings.Repeat("a1B2", 9) }

// everyMemoryCall makes each of the ten calls with an empty request.
func everyMemoryCall(h *contractHost, step string, client memoryv1connect.MemoryServiceClient) {
	h.t.Helper()
	contractCall(h, step+" list", client.ListEntries, &memoryv1.ListEntriesRequest{})
	contractCall(h, step+" search", client.SearchEntries, &memoryv1.SearchEntriesRequest{})
	contractCall(h, step+" get", client.GetEntry, &memoryv1.GetEntryRequest{})
	contractCall(h, step+" history", client.GetEntryHistory, &memoryv1.GetEntryHistoryRequest{})
	contractCall(h, step+" write", client.WriteEntry, &memoryv1.WriteEntryRequest{})
	contractCall(h, step+" verify", client.VerifyEntry, &memoryv1.VerifyEntryRequest{})
	contractCall(h, step+" restore", client.RestoreEntry, &memoryv1.RestoreEntryRequest{})
	contractCall(h, step+" export", client.ExportMemory, &memoryv1.ExportMemoryRequest{})
	contractCall(h, step+" preview", client.PreviewImport, &memoryv1.PreviewImportRequest{})
	contractCall(h, step+" apply", client.ApplyImport, &memoryv1.ApplyImportRequest{})
}

func runMemoryReads(h *contractHost) {
	h.values.memory = true
	unannounced := memoryv1connect.NewMemoryServiceClient(h.connect().hc, probeBaseURL)
	everyMemoryCall(h, "before hello", unannounced)
	_, cli := h.memoryClient(hostv1.ClientKind_CLIENT_KIND_CLI)
	everyMemoryCall(h, "empty", cli)

	verified, unverified := true, false
	for _, tc := range []struct {
		step string
		req  *memoryv1.ListEntriesRequest
	}{
		{"all", &memoryv1.ListEntriesRequest{}},
		{"facts", &memoryv1.ListEntriesRequest{Kind: memoryv1.MemoryKind_MEMORY_KIND_FACT}},
		{"verified", &memoryv1.ListEntriesRequest{Verified: &verified}},
		{"unverified", &memoryv1.ListEntriesRequest{Verified: &unverified}},
		{"by an agent", &memoryv1.ListEntriesRequest{Author: memoryv1.MemoryAuthor_MEMORY_AUTHOR_AGENT}},
		{"invalid ones", &memoryv1.ListEntriesRequest{Validity: memoryv1.MemoryValidity_MEMORY_VALIDITY_INVALID}},
		{"an unknown kind", &memoryv1.ListEntriesRequest{Kind: 99}},
		{"an unknown author", &memoryv1.ListEntriesRequest{Author: 99}},
		{"an unknown validity", &memoryv1.ListEntriesRequest{Validity: 99}},
	} {
		tc.req.WorkspaceId = memoryWorkspace
		contractCall(h, "list "+tc.step, cli.ListEntries, tc.req)
	}
	contractCall(h, "list another workspace", cli.ListEntries, &memoryv1.ListEntriesRequest{WorkspaceId: otherWorkspace})
	contractCall(h, "list no workspace", cli.ListEntries, &memoryv1.ListEntriesRequest{WorkspaceId: nothing})

	runMemorySearches(h, cli)
	runMemoryGets(h, cli)
}

func runMemorySearches(h *contractHost, cli memoryv1connect.MemoryServiceClient) {
	h.t.Helper()
	unverified := false
	queries := []string{
		wordVault, "the record", "seal", "sealed records", "mật khẩu", "mat khau", "Đăng nhập", "dang nhap", "ăng nh", "relaese",
		"checkout branch", "<a & b>", "é", "a", "rel", "\"", "vault OR socket", "NEAR(vault", "nothing-like-it", "",
	}
	for i, query := range queries {
		step := "search " + strconv.Itoa(i) + " " + query
		contractCall(h, step, cli.SearchEntries, &memoryv1.SearchEntriesRequest{WorkspaceId: memoryWorkspace, Query: query})
	}
	found := answered(h, contractCall(h, "search that finds", cli.SearchEntries,
		&memoryv1.SearchEntriesRequest{WorkspaceId: memoryWorkspace, Query: "mat khau"}))
	if len(found.GetResults()) == 0 {
		h.t.Fatalf("the %s host found nothing", h.kind)
	}
	contractCall(h, "search with a limit", cli.SearchEntries,
		&memoryv1.SearchEntriesRequest{WorkspaceId: memoryWorkspace, Query: wordThe, Limit: 1})
	contractCall(h, "search notes", cli.SearchEntries,
		&memoryv1.SearchEntriesRequest{WorkspaceId: memoryWorkspace, Query: wordThe, Kind: memoryv1.MemoryKind_MEMORY_KIND_NOTE})
	contractCall(h, "search unverified", cli.SearchEntries,
		&memoryv1.SearchEntriesRequest{WorkspaceId: memoryWorkspace, Query: wordThe, Verified: &unverified, IncludeInvalid: true})
	contractCall(h, "search another workspace", cli.SearchEntries,
		&memoryv1.SearchEntriesRequest{WorkspaceId: otherWorkspace, Query: wordVault})
}

func runMemoryGets(h *contractHost, cli memoryv1connect.MemoryServiceClient) {
	h.t.Helper()
	answered(h, contractCall(h, "get by id", cli.GetEntry,
		&memoryv1.GetEntryRequest{WorkspaceId: memoryWorkspace, Id: seededFact}))
	contractCall(h, "get by label", cli.GetEntry,
		&memoryv1.GetEntryRequest{WorkspaceId: memoryWorkspace, Label: "release checklist"})
	contractCall(h, "get what is not there", cli.GetEntry, &memoryv1.GetEntryRequest{WorkspaceId: memoryWorkspace, Id: nothing})
	contractCall(h, "get from another workspace", cli.GetEntry,
		&memoryv1.GetEntryRequest{WorkspaceId: otherWorkspace, Id: seededFact})
	contractCall(h, "history", cli.GetEntryHistory,
		&memoryv1.GetEntryHistoryRequest{WorkspaceId: memoryWorkspace, EntryId: seededAgent})
	contractCall(h, "history from another workspace", cli.GetEntryHistory,
		&memoryv1.GetEntryHistoryRequest{WorkspaceId: otherWorkspace, EntryId: seededAgent})
	exportMemory(h, "export", cli, memoryWorkspace)
	exportMemory(h, "export an empty workspace", cli, otherWorkspace)
}

// listAfterWrites records a list by id. The Go host and fugue-hostd stamp
// their writes with their own clocks, and two of one millisecond are ordered by
// id on one host and by time on the other; the order itself is compared over
// the seed.
func listAfterWrites(h *contractHost, step string, client memoryv1connect.MemoryServiceClient) {
	h.t.Helper()
	res, err := client.ListEntries(h.context(), connectRequest(&memoryv1.ListEntriesRequest{WorkspaceId: memoryWorkspace}))
	h.bounded()
	if err != nil {
		h.t.Fatalf("%s: the %s host refused: %v", step, h.kind, refusal(h.t, err))
	}
	slices.SortFunc(res.Msg.Entries, func(a, b *memoryv1.MemoryEntry) int { return strings.Compare(a.GetId(), b.GetId()) })
	h.record(step, answer(h.t, res.Msg))
}

// exportMemory records an export with the times of the case replaced, and
// returns the file.
func exportMemory(h *contractHost, step string, client memoryv1connect.MemoryServiceClient, workspaceID string) string {
	h.t.Helper()
	res, err := client.ExportMemory(h.context(), connectRequest(&memoryv1.ExportMemoryRequest{WorkspaceId: workspaceID}))
	h.bounded()
	if err != nil {
		h.record(step, refusal(h.t, err))
		return ""
	}
	h.record(step, map[string]any{"file": h.values.exportText(res.Msg.GetContent())})
	return string(res.Msg.GetContent())
}

func runMemoryWrites(h *contractHost) {
	h.values.memory = true
	conn, client := h.memoryClient(hostv1.ClientKind_CLIENT_KIND_APP)
	stream := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: memoryTopic})
	h.record("snapshot", stream.next())

	added := answered(h, contractCall(h, "add", client.WriteEntry, &memoryv1.WriteEntryRequest{
		WorkspaceId: memoryWorkspace, Op: memoryv1.WriteEntryOp_WRITE_ENTRY_OP_ADD,
		Kind: memoryv1.MemoryKind_MEMORY_KIND_HOWTO, Label: "  run <the> tests & lint ",
		Summary: "Run the task target of the tests before every push.", Body: "First the tests.\r\nThen the lint.\n",
		Keywords: []string{"checks", "kiểm thử", "checks"},
		Anchors:  []*memoryv1.MemoryAnchorInput{{RootName: memoryRoot, RelPath: "docs/b.md"}, {RootName: memoryRoot, RelPath: anchoredFile}},
	}))
	h.record("add event", stream.next())
	id := added.GetEntry().GetId()

	update := func(revision uint64, summary string) *memoryv1.WriteEntryRequest {
		return &memoryv1.WriteEntryRequest{
			WorkspaceId: memoryWorkspace, Op: memoryv1.WriteEntryOp_WRITE_ENTRY_OP_UPDATE, Id: id, ExpectedRevision: revision,
			Kind: memoryv1.MemoryKind_MEMORY_KIND_HOWTO, Label: "run the tests", Summary: summary,
		}
	}
	contractCall(h, "update a stale revision", client.WriteEntry, update(7, "Run the tests and then the lint."))
	answered(h, contractCall(h, "update", client.WriteEntry, update(1, "Run the tests and then the lint.")))
	h.record("update event", stream.next())

	contractCall(h, "verify a stale revision", client.VerifyEntry,
		&memoryv1.VerifyEntryRequest{WorkspaceId: memoryWorkspace, Id: seededAgent, ExpectedRevision: 2})
	answered(h, contractCall(h, "verify", client.VerifyEntry,
		&memoryv1.VerifyEntryRequest{WorkspaceId: memoryWorkspace, Id: seededAgent, ExpectedRevision: 1}))
	h.record("verify event", stream.next())

	invalidate := &memoryv1.WriteEntryRequest{
		WorkspaceId: memoryWorkspace, Op: memoryv1.WriteEntryOp_WRITE_ENTRY_OP_INVALIDATE, Id: seededNote, ExpectedRevision: 1,
		Reason: "replaced by the pipeline", SupersededBy: seededFact,
	}
	answered(h, contractCall(h, "invalidate", client.WriteEntry, invalidate))
	h.record("invalidate event", stream.next())
	contractCall(h, "invalidate again", client.WriteEntry, invalidate)
	answered(h, contractCall(h, "restore", client.RestoreEntry, &memoryv1.RestoreEntryRequest{
		WorkspaceId: memoryWorkspace, Id: seededNote, RestoreRevision: 1, ExpectedRevision: 2,
	}))
	h.record("restore event", stream.next())
	contractCall(h, "restore no revision", client.RestoreEntry, &memoryv1.RestoreEntryRequest{
		WorkspaceId: memoryWorkspace, Id: seededNote, RestoreRevision: 9, ExpectedRevision: 3,
	})

	// The id of the added entry differs from host to host, so no step is named by it.
	for i, entry := range []string{id, seededNote, seededAgent} {
		contractCall(h, "history "+strconv.Itoa(i), client.GetEntryHistory,
			&memoryv1.GetEntryHistoryRequest{WorkspaceId: memoryWorkspace, EntryId: entry})
	}
	listAfterWrites(h, "list after", client)
	later := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: memoryTopic})
	h.record("snapshot after", later.next())
	later.cancel()
	stream.cancel()
}

// writeRefusals are one request per rule a write can break.
func writeRefusals() []struct {
	step string
	edit func(*memoryv1.WriteEntryRequest)
} {
	type refusalCase = struct {
		step string
		edit func(*memoryv1.WriteEntryRequest)
	}
	set := func(step string, edit func(*memoryv1.WriteEntryRequest)) refusalCase { return refusalCase{step, edit} }
	secret := memorySecret()
	return []refusalCase{
		set("no op", func(r *memoryv1.WriteEntryRequest) { r.Op = 0 }),
		set("an unknown op", func(r *memoryv1.WriteEntryRequest) { r.Op = 99 }),
		set("no kind", func(r *memoryv1.WriteEntryRequest) { r.Kind = 0 }),
		set("an unknown kind", func(r *memoryv1.WriteEntryRequest) { r.Kind = 99 }),
		set("no workspace", func(r *memoryv1.WriteEntryRequest) { r.WorkspaceId = " " }),
		set("an unknown workspace", func(r *memoryv1.WriteEntryRequest) { r.WorkspaceId = nothing }),
		set("no label", func(r *memoryv1.WriteEntryRequest) { r.Label = "" }),
		set("a long label", func(r *memoryv1.WriteEntryRequest) { r.Label = strings.Repeat("a ", 100) }),
		set("a taken label", func(r *memoryv1.WriteEntryRequest) { r.Label = "house style" }),
		set("no summary", func(r *memoryv1.WriteEntryRequest) { r.Summary = "" }),
		set("a long body", func(r *memoryv1.WriteEntryRequest) { r.Body = strings.Repeat("a ", 9000) }),
		set("a long keyword", func(r *memoryv1.WriteEntryRequest) { r.Keywords = []string{strings.Repeat("a", 500)} }),
		set("many keywords", func(r *memoryv1.WriteEntryRequest) { r.Keywords = slices.Repeat([]string{"a", "b", "c"}, 20) }),
		set("another language", func(r *memoryv1.WriteEntryRequest) {
			r.Summary = "Chúng ta luôn luôn chạy kiểm thử trước khi đẩy mã lên kho chung."
		}),
		set("a secret in the label", func(r *memoryv1.WriteEntryRequest) { r.Label = secret }),
		set("a secret in the summary", func(r *memoryv1.WriteEntryRequest) { r.Summary = "The token is " + secret }),
		set("a secret in the body", func(r *memoryv1.WriteEntryRequest) { r.Body = "token: " + secret }),
		set("a secret in a keyword", func(r *memoryv1.WriteEntryRequest) { r.Keywords = []string{secret} }),
		set("a password", func(r *memoryv1.WriteEntryRequest) { r.Body = "password = correct-horse-9-battery" }),
		set("an anchor on no root", func(r *memoryv1.WriteEntryRequest) {
			r.Anchors = []*memoryv1.MemoryAnchorInput{{RootName: nothing, RelPath: anchoredFile}}
		}),
		set("an anchor outside its root", func(r *memoryv1.WriteEntryRequest) {
			r.Anchors = []*memoryv1.MemoryAnchorInput{{RootName: memoryRoot, RelPath: "../f/config.toml"}}
		}),
		set("an anchor on no file", func(r *memoryv1.WriteEntryRequest) {
			r.Anchors = []*memoryv1.MemoryAnchorInput{{RootName: memoryRoot, RelPath: nothing}}
		}),
		set("an update of nothing", func(r *memoryv1.WriteEntryRequest) {
			r.Op, r.Id, r.ExpectedRevision = memoryv1.WriteEntryOp_WRITE_ENTRY_OP_UPDATE, nothing, 1
		}),
		set("an invalidation with no reason", func(r *memoryv1.WriteEntryRequest) {
			r.Op, r.Id, r.ExpectedRevision = memoryv1.WriteEntryOp_WRITE_ENTRY_OP_INVALIDATE, seededFact, 1
		}),
		set("an invalidation with a secret", func(r *memoryv1.WriteEntryRequest) {
			r.Op, r.Id, r.ExpectedRevision, r.Reason = memoryv1.WriteEntryOp_WRITE_ENTRY_OP_INVALIDATE, seededFact, 1, secret
		}),
		set(overLimit, func(r *memoryv1.WriteEntryRequest) { r.Body = strings.Repeat("a", 256<<10) }),
	}
}

func runMemoryRefusals(h *contractHost) {
	h.values.memory = true
	_, client := h.memoryClient(hostv1.ClientKind_CLIENT_KIND_TUI)
	for _, tc := range writeRefusals() {
		req := &memoryv1.WriteEntryRequest{
			WorkspaceId: memoryWorkspace, Op: memoryv1.WriteEntryOp_WRITE_ENTRY_OP_ADD,
			Kind: memoryv1.MemoryKind_MEMORY_KIND_NOTE, Label: "a new one", Summary: "A note for the refusals.",
		}
		tc.edit(req)
		contractCall(h, tc.step, client.WriteEntry, req)
	}
	// The Go host takes these from the app alone.
	for _, kind := range []hostv1.ClientKind{hostv1.ClientKind_CLIENT_KIND_CLI, hostv1.ClientKind_CLIENT_KIND_APP_BACKGROUND} {
		_, other := h.memoryClient(kind)
		contractCall(h, "preview as "+kind.String(), other.PreviewImport,
			&memoryv1.PreviewImportRequest{WorkspaceId: memoryWorkspace, Content: []byte("x")})
		contractCall(h, "apply as "+kind.String(), other.ApplyImport,
			&memoryv1.ApplyImportRequest{WorkspaceId: memoryWorkspace, PreviewId: nothing})
		contractCall(h, "apply an unknown choice as "+kind.String(), other.ApplyImport, &memoryv1.ApplyImportRequest{
			Choices: []*memoryv1.MemoryImportItemChoice{{Choice: 99}},
		})
	}
}
