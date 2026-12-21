package hostapi

import (
	"cmp"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
)

func TestTranscriptRowsRPCReturnsRowsAndPresentation(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	session := v.start(t, "transcript-rows-start", wsID)
	if err := v.send(t, "transcript-rows-send", session.SessionId, "rows-body"); err != nil {
		t.Fatal(err)
	}
	rows, err := v.transcripts.TranscriptRows(t.Context(), connect.NewRequest(&transcriptv1.TranscriptRowsRequest{SessionId: session.SessionId}))
	if err != nil {
		t.Fatal(err)
	}
	var user *transcriptv1.TranscriptRowRecord
	for _, row := range rows.Msg.Rows {
		if row.Type == "user" {
			user = row
		}
	}
	if user == nil || user.ItemId == "" || rows.Msg.Sequence == 0 {
		t.Fatalf("rows response = %+v", rows.Msg)
	}
	if !hasPresentation(rows.Msg.Items, user.ItemId) {
		t.Fatalf("the user row has no presentation: %+v", rows.Msg.Items)
	}
	assertRowsHaveItems(t, rows.Msg.Rows, rows.Msg.Items)
	if rows.Msg.StartSequence == 0 || rows.Msg.EndSequence < rows.Msg.StartSequence || rows.Msg.PartialTurn {
		t.Fatalf("window bounds = %d..%d partial %v", rows.Msg.StartSequence, rows.Msg.EndSequence, rows.Msg.PartialTurn)
	}
}

// assertRowsHaveItems checks that every item id a row, a group or one of its entries names has an item.
func assertRowsHaveItems(t *testing.T, rows []*transcriptv1.TranscriptRowRecord, items []*transcriptv1.TranscriptRowItem) {
	t.Helper()
	have := map[string]bool{}
	for _, item := range items {
		have[item.ItemId] = true
	}
	var named []string
	for _, row := range rows {
		named = append(named, row.ItemId)
		if row.Group == nil {
			continue
		}
		named = append(named, row.Group.ItemIds...)
		for _, entry := range row.Group.Entries {
			named = append(named, entry.ItemId)
			named = append(named, entry.ChildItemIds...)
			named = append(named, entry.ItemIds...)
		}
	}
	for _, id := range named {
		if id != "" && !have[id] {
			t.Errorf("a row names %q and the response has no item for it", id)
		}
	}
}

func TestTranscriptSubagentRowsResponseCarriesTheItemsOfItsRows(t *testing.T) {
	t.Parallel()
	result := app.TranscriptRowsResult{
		Rows:  []app.TranscriptRow{{Key: "work:s1", Group: &app.TranscriptRowGroup{ItemIDs: []string{"s1", "s2"}, Entries: []app.TranscriptRowGroupEntry{{Key: "s1", ItemID: "s1", Children: []string{"s2"}}}}}},
		Items: []app.TranscriptRowItem{{ID: "s1", Sequence: 1, Revision: 1}, {ID: "s2", Sequence: 2, Revision: 1}},
	}
	out := protoSubagentRows(&result)
	if len(out.Items) != 2 {
		t.Fatalf("items = %+v", out.Items)
	}
	assertRowsHaveItems(t, out.Rows, out.Items)
}

func hasPresentation(items []*transcriptv1.TranscriptRowItem, id string) bool {
	for _, item := range items {
		if item.ItemId == id && item.Spec != nil && item.Revision > 0 && item.Sequence > 0 {
			return true
		}
	}
	return false
}

func TestTranscriptSubagentRPCsOnASessionWithoutSubagents(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	session := v.start(t, "transcript-subagents-start", wsID)
	subagents, err := v.transcripts.TranscriptSubagents(t.Context(), connect.NewRequest(&transcriptv1.TranscriptSubagentsRequest{SessionId: session.SessionId}))
	if err != nil || subagents.Msg.Total != 0 {
		t.Fatalf("subagents = %+v, %v", subagents, err)
	}
	_, err = v.transcripts.TranscriptSubagentRows(t.Context(), connect.NewRequest(&transcriptv1.TranscriptSubagentRowsRequest{SessionId: session.SessionId, SubagentItemId: "nope"}))
	if connect.CodeOf(err) != connect.CodeNotFound {
		t.Fatalf("an unknown run: %v", err)
	}
}

// alloc points *p at a new zero value, so a test fills a detail without naming its domain type.
func alloc[T any](p **T) *T {
	*p = new(T)
	return *p
}

func TestTranscriptRowSpecMappingCoversEveryDetail(t *testing.T) {
	t.Parallel()
	var spec app.TranscriptRowSpec
	spec.Verb, spec.Tally, spec.Hidden = "hook", 3, true
	hook := alloc(&spec.Detail.Hook)
	hook.Name, hook.Mark, hook.ExitCode = "SessionStart · startup", "✓", "0"
	if got := protoRowSpec(&spec).GetHook(); got.GetName() != "SessionStart · startup" || got.GetMark() != "✓" || got.GetExitCode() != "0" {
		t.Fatalf("hook = %+v", got)
	}
	if mapped := protoRowSpec(&spec); mapped.Tally != 3 || !mapped.Hidden || mapped.Verb != "hook" {
		t.Fatalf("spec = %+v", mapped)
	}
}

func TestTranscriptRowSpecMappingCoversTheOtherDetails(t *testing.T) {
	t.Parallel()
	var compacted app.TranscriptRowSpec
	alloc(&compacted.Detail.Compacted).Title = "Context compacted"
	if got := protoRowSpec(&compacted).GetCompacted(); got.GetTitle() != "Context compacted" {
		t.Fatalf("compacted = %+v", got)
	}
	var exit app.TranscriptRowSpec
	alloc(&exit.Detail.VendorExit).Locked = true
	if got := protoRowSpec(&exit).GetVendorExit(); !got.GetLocked() {
		t.Fatalf("vendor exit = %+v", got)
	}
	var change app.TranscriptRowSpec
	alloc(&change.Detail.CodeChange).Link = "https://example.test/pr/1"
	if got := protoRowSpec(&change).GetCodeChange(); got.GetLink() != "https://example.test/pr/1" {
		t.Fatalf("code change = %+v", got)
	}
	var diff app.TranscriptRowSpec
	turn := alloc(&diff.Detail.TurnDiff)
	turn.ChangedFiles = 2
	file := push(&turn.Files)
	file.Header, file.Added = "modified a.go", 4
	got := protoRowSpec(&diff).GetTurnDiff()
	if got.GetChangedFiles() != 2 || len(got.GetFiles()) != 1 || got.GetFiles()[0].GetAdded() != 4 {
		t.Fatalf("turn diff = %+v", got)
	}
	var reasoning app.TranscriptRowSpec
	thought := alloc(&reasoning.Detail.Reasoning)
	thought.Label, thought.OpenByDefault = "Thought for 6s", true
	if got := protoRowSpec(&reasoning).GetReasoning(); got.GetLabel() != "Thought for 6s" || !got.GetOpenByDefault() {
		t.Fatalf("reasoning = %+v", got)
	}
	if protoRowSpec(&app.TranscriptRowSpec{}).Detail != nil {
		t.Fatal("a spec with no detail maps none")
	}
}

// push appends a zero element and returns it.
func push[T any](items *[]T) *T {
	*items = append(*items, *new(T))
	return &(*items)[len(*items)-1]
}

func TestTranscriptRowsRPCCarriesTheAnnotationsOfAMessage(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	session := v.start(t, "transcript-annot-start", wsID)
	if err := v.send(t, "transcript-annot-send", session.SessionId, "look at @cmd/a.go:3-5 and https://x.test"); err != nil {
		t.Fatal(err)
	}
	rows, err := v.transcripts.TranscriptRows(t.Context(), connect.NewRequest(&transcriptv1.TranscriptRowsRequest{SessionId: session.SessionId}))
	if err != nil {
		t.Fatal(err)
	}
	var annotations *transcriptv1.TranscriptTextAnnotations
	for _, item := range rows.Msg.Items {
		annotations = cmp.Or(annotations, item.Spec.GetAnnotations())
	}
	if annotations == nil || len(annotations.Links) != 0 || len(annotations.FileRefs) != 1 {
		t.Fatalf("a user message carries its mention only: %+v", annotations)
	}
	assertMentionRef(t, annotations.FileRefs[0])
}

func assertMentionRef(t *testing.T, ref *transcriptv1.TranscriptFileRefAnnotation) {
	t.Helper()
	if ref.Kind != "mention" || ref.Path != "cmd/a.go" || ref.Line != 3 || ref.LineEnd != 5 || ref.Start != 8 || ref.End != 21 {
		t.Fatalf("file ref = %+v", ref)
	}
}

func TestProtoTextAnnotationsMapsEveryField(t *testing.T) {
	t.Parallel()
	in := &app.TranscriptTextAnnotations{
		Truncated: true,
		Links: []app.TranscriptLinkAnnotation{{
			URL: "https://github.com/o/r/pull/7", Kind: "web", Openable: true, PublicHTTPS: true,
			BadgeKind: "pull-request", BadgeLabel: "o/r#7",
		}},
		Images:   []app.TranscriptImageAnnotation{{Src: "https://127.0.0.1/a.png", Kind: "remote", LocalPath: "p"}},
		FileRefs: []app.TranscriptFileRefAnnotation{{Kind: annotationKindCode, Start: 2, End: 9, Text: "a.go:3-5"}},
	}
	in.FileRefs[0].Path, in.FileRefs[0].Line, in.FileRefs[0].LineEnd, in.FileRefs[0].Folder = "a.go", 3, 5, true
	out := protoTextAnnotations(in)
	if !out.Truncated {
		t.Fatal("truncated is not carried")
	}
	assertMappedLink(t, out.Links[0], in.Links[0].URL)
	assertMappedImage(t, out.Images[0])
	assertMappedRef(t, out.FileRefs[0])
	if protoTextAnnotations(nil) != nil {
		t.Fatal("no annotations stay unset")
	}
}

func assertMappedLink(t *testing.T, link *transcriptv1.TranscriptLinkAnnotation, url string) {
	t.Helper()
	if !link.Openable || !link.PublicHttps || link.Kind != "web" || link.BadgeKind != "pull-request" || link.BadgeLabel != "o/r#7" || link.Url != url {
		t.Fatalf("link = %+v", link)
	}
}

func assertMappedImage(t *testing.T, image *transcriptv1.TranscriptImageAnnotation) {
	t.Helper()
	if image.Allowed || image.Kind != "remote" || image.LocalPath != "p" || image.Src != "https://127.0.0.1/a.png" {
		t.Fatalf("image = %+v", image)
	}
}

func assertMappedRef(t *testing.T, ref *transcriptv1.TranscriptFileRefAnnotation) {
	t.Helper()
	if ref.Kind != annotationKindCode || ref.Start != 2 || ref.End != 9 || ref.Text != "a.go:3-5" || ref.Path != "a.go" || ref.Line != 3 || ref.LineEnd != 5 || !ref.Folder {
		t.Fatalf("file ref = %+v", ref)
	}
}

const annotationKindCode = "code"
