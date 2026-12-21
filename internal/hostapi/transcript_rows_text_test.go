package hostapi

import (
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
)

func TestTranscriptRowsRPCCarriesTheTextOfAMessage(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	session := v.start(t, "transcript-text-start", wsID)
	if err := v.send(t, "transcript-text-send", session.SessionId, "the text of the window"); err != nil {
		t.Fatal(err)
	}
	rows, err := v.transcripts.TranscriptRows(t.Context(), connect.NewRequest(&transcriptv1.TranscriptRowsRequest{SessionId: session.SessionId}))
	if err != nil {
		t.Fatal(err)
	}
	var found bool
	for _, item := range rows.Msg.Items {
		if m := item.GetMessage(); m != nil && m.GetText() == "the text of the window" {
			found = !m.GetTruncated() && !m.GetTextDeferred() && !m.GetLocked() && m.GetOmittedBytes() == 0
		}
	}
	if !found {
		t.Fatalf("no item carries the message text: %+v", rows.Msg.Items)
	}
}

func TestProtoMessageTextMapsEveryField(t *testing.T) {
	t.Parallel()
	if protoMessageText(nil) != nil {
		t.Fatal("no text maps to none")
	}
	got := protoMessageText(&app.TranscriptMessageText{
		Text: "t", Truncated: true, OmittedBytes: 9, TextDeferred: true, Locked: true, Streaming: true,
		Note: "n", ShowMoreLabel: "s", Placeholder: "p",
	})
	if got.Text != "t" || !got.Truncated || got.OmittedBytes != 9 || !got.TextDeferred || !got.Locked || !got.Streaming ||
		got.Note != "n" || got.ShowMoreLabel != "s" || got.Placeholder != "p" {
		t.Fatalf("message = %+v", got)
	}
}

func TestProtoMessageTextMapsTheTimeAndCopyWording(t *testing.T) {
	t.Parallel()
	got := protoMessageText(&app.TranscriptMessageText{
		TimeLabel: "14:32", TimeFull: "Dec 6, 2026, 14:32", CopyLabel: "Copy markdown", CopiedLabel: "Copied",
	})
	if got.GetTimeLabel() != "14:32" || got.GetTimeFull() != "Dec 6, 2026, 14:32" {
		t.Fatalf("time = %q, %q", got.GetTimeLabel(), got.GetTimeFull())
	}
	if got.GetCopyLabel() != "Copy markdown" || got.GetCopiedLabel() != "Copied" {
		t.Fatalf("copy = %q, %q", got.GetCopyLabel(), got.GetCopiedLabel())
	}
}

func TestTranscriptRowLabelsAreMapped(t *testing.T) {
	t.Parallel()
	var hook app.TranscriptRowSpec
	alloc(&hook.Detail.Hook).Title = "the hook"
	var compacted app.TranscriptRowSpec
	alloc(&compacted.Detail.Compacted).Label = "Compacting context"
	var exit app.TranscriptRowSpec
	alloc(&exit.Detail.VendorExit).LockedLabel = "locked"
	var change app.TranscriptRowSpec
	alloc(&change.Detail.CodeChange).OpenLabel = "Open"
	var diff app.TranscriptRowSpec
	turn := alloc(&diff.Detail.TurnDiff)
	turn.PartialLabel, turn.OverlappedLabel, turn.FilesNote = "partial", "overlapped", "short"
	if protoRowSpec(&hook).GetHook().GetTitle() != "the hook" ||
		protoRowSpec(&compacted).GetCompacted().GetLabel() != "Compacting context" ||
		protoRowSpec(&exit).GetVendorExit().GetLockedLabel() != "locked" ||
		protoRowSpec(&change).GetCodeChange().GetOpenLabel() != "Open" {
		t.Fatal("a row label did not reach the proto")
	}
	got := protoRowSpec(&diff).GetTurnDiff()
	if got.GetPartialLabel() != "partial" || got.GetOverlappedLabel() != "overlapped" || got.GetFilesNote() != "short" {
		t.Fatalf("turn diff = %+v", got)
	}
	row := app.TranscriptRow{Group: &app.TranscriptRowGroup{FailedLabel: "2 failed"}}
	if protoRowRecord(&row).GetGroup().GetFailedLabel() != "2 failed" {
		t.Fatal("the failed pill did not reach the proto")
	}
}

func TestProtoCompactedRowMapsItsStamps(t *testing.T) {
	t.Parallel()
	var spec app.TranscriptRowSpec
	row := alloc(&spec.Detail.Compacted)
	row.StartedUnixMillis, row.UpdatedUnixMillis = 1000, 5000
	got := protoRowSpec(&spec).GetCompacted()
	if got.GetStartedUnixMillis() != 1000 || got.GetUpdatedUnixMillis() != 5000 {
		t.Fatalf("compacted = %+v", got)
	}
}
