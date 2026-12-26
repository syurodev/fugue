package main

import (
	"regexp"
	"strings"

	"connectrpc.com/connect"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	memoryv1 "github.com/syurodev/fugue/pkg/pb/fugue/memory/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/memory/v1/memoryv1connect"
)

var exportedAtLine = regexp.MustCompile(`(?m)^exported_at: .*$`)

func connectRequest[T any](msg *T) *connect.Request[T] { return connect.NewRequest(msg) }

// importFile is the export of the seeded workspace as a person might send it
// back: one entry as it is, one changed, one under an id of its own and the
// label it had, one that holds a secret, and one new.
func importFile(h *contractHost, exported string) []byte {
	h.t.Helper()
	// The time of the export differs from host to host.
	text := exportedAtLine.ReplaceAllString(exported, `exported_at: "2026-01-02T03:04:05Z"`)
	change := func(old, updated string) {
		if !strings.Contains(text, old) {
			h.t.Fatalf("the export does not hold %q", old)
		}
		text = strings.Replace(text, old, updated, 1)
	}
	change("Every commit carries the ticket", "Every commit names the ticket")
	change("id: "+seededFact+"\n", "id: import-1\n")
	change("The release is built from a clean checkout", "The token is "+memorySecret()+" from a clean checkout")
	// The new one is a copy of the last entry under an id and a label of its own.
	const open, end = "<!-- fugue:entry -->", "<!-- /fugue:entry -->\n"
	for _, part := range strings.SplitAfter(text, end) {
		if at := strings.Index(part, open); at >= 0 && strings.Contains(part, "id: "+seededAgent+"\n") {
			added := strings.Replace(part[at:], "id: "+seededAgent+"\n", "id: import-2\n", 1)
			return []byte(text + "\n" + strings.Replace(added, "label: socket path", "label: socket place", 1))
		}
	}
	h.t.Fatal("the export does not hold the entry of the agent")
	return nil
}

// everyClass fails the case when the file no longer holds one item of each
// class: the hosts would agree about less.
func everyClass(h *contractHost, preview *memoryv1.PreviewImportResponse) {
	h.t.Helper()
	seen := map[memoryv1.MemoryImportClass]bool{}
	for _, item := range preview.GetItems() {
		seen[item.GetItemClass()] = true
	}
	// Every class but the unspecified one.
	if len(seen) != len(memoryv1.MemoryImportClass_name)-1 {
		h.t.Fatalf("the %s host shows the classes %v", h.kind, seen)
	}
}

func previewImport(h *contractHost, step string, client memoryv1connect.MemoryServiceClient, workspaceID string, file []byte) *memoryv1.PreviewImportResponse {
	h.t.Helper()
	return contractCall(h, step, client.PreviewImport,
		&memoryv1.PreviewImportRequest{WorkspaceId: workspaceID, Content: file})
}

// takeAll answers every item with its own choice: the changed one is taken and
// the one whose label is taken is renamed.
func takeAll(preview *memoryv1.PreviewImportResponse) []*memoryv1.MemoryImportItemChoice {
	// Every other class keeps its default.
	choices := map[memoryv1.MemoryImportClass]memoryv1.MemoryImportChoice{
		memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_CONFLICT:       memoryv1.MemoryImportChoice_MEMORY_IMPORT_CHOICE_TAKE_IMPORTED,
		memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_LABEL_CONFLICT: memoryv1.MemoryImportChoice_MEMORY_IMPORT_CHOICE_RENAME,
	}
	out := make([]*memoryv1.MemoryImportItemChoice, 0, len(preview.GetItems()))
	for _, item := range preview.GetItems() {
		choice, chosen := choices[item.GetItemClass()]
		if !chosen {
			continue
		}
		answer := &memoryv1.MemoryImportItemChoice{ItemId: item.GetItemId(), Choice: choice}
		if choice == memoryv1.MemoryImportChoice_MEMORY_IMPORT_CHOICE_RENAME {
			answer.NewLabel = "vault records, imported"
		}
		out = append(out, answer)
	}
	return out
}

func runMemoryImport(h *contractHost) {
	h.values.memory = true
	conn, client := h.memoryClient(hostv1.ClientKind_CLIENT_KIND_APP)
	file := importFile(h, exportMemory(h, "export", client, memoryWorkspace))
	stream := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: memoryTopic})
	h.record("snapshot", stream.next())

	previewImport(h, "preview nothing", client, memoryWorkspace, nil)
	previewImport(h, "preview another format", client, memoryWorkspace, []byte("# notes\n"))
	previewImport(h, "preview no workspace", client, " ", file)
	previewImport(h, "preview an unknown workspace", client, nothing, file)

	apply := func(step, previewID string, choices []*memoryv1.MemoryImportItemChoice) *memoryv1.ApplyImportResponse {
		return contractCall(h, step, client.ApplyImport, &memoryv1.ApplyImportRequest{
			WorkspaceId: memoryWorkspace, PreviewId: previewID, ImportFile: "notes.md", Choices: choices,
		})
	}
	apply("apply without a preview", "", nil)
	apply("apply an unknown preview", nothing, nil)

	stale := previewImport(h, "preview before a change", client, memoryWorkspace, file)
	answered(h, contractCall(h, "a change", client.WriteEntry, &memoryv1.WriteEntryRequest{
		WorkspaceId: memoryWorkspace, Op: memoryv1.WriteEntryOp_WRITE_ENTRY_OP_ADD,
		Kind: memoryv1.MemoryKind_MEMORY_KIND_NOTE, Label: "meanwhile", Summary: "A note written after the preview.",
	}))
	h.record("change event", stream.next())
	apply("apply a stale preview", stale.GetPreviewId(), takeAll(stale))
	listAfterWrites(h, "nothing was written", client)

	preview := answered(h, previewImport(h, "preview", client, memoryWorkspace, file))
	everyClass(h, preview)
	contractCall(h, "apply in another workspace", client.ApplyImport,
		&memoryv1.ApplyImportRequest{WorkspaceId: otherWorkspace, PreviewId: preview.GetPreviewId()})
	applied := answered(h, apply("apply", preview.GetPreviewId(), takeAll(preview)))
	for i := range applied.GetWritten() {
		h.record("apply event "+string(rune('a'+i)), stream.next())
	}
	apply("apply twice", preview.GetPreviewId(), takeAll(preview))
	listAfterWrites(h, "list after", client)
	stream.cancel()
}
