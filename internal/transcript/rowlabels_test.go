package transcript

import "testing"

const (
	oneFailed         = "1 failed"
	compactedHeadline = "Context compacted"
	compactingText    = "compacting"
	statusCode        = "status"
	didNotFinish      = "Compaction did not finish"
	doneHeadline      = "Context compacted (950 tokens before)"
)

func TestTheHostWordsEveryLabelOfAQuietRow(t *testing.T) {
	t.Parallel()
	for _, tt := range []struct {
		name, text, code, want string
	}{
		{"running", compactingText, statusCode, "Compacting context\u2026"},
		{"failed without a text", "", codeCompactFailed, didNotFinish},
		{"failed with its text", "Out of room", "compact_failed", "Out of room"},
		{"done", doneHeadline, "compacted", doneHeadline},
	} {
		item := notice(tt.code, tt.text)
		spec := InspectRow(&item)
		spec.fillDetail(&item, vendorClaude)
		if got := spec.Detail.Compacted.Label; got != tt.want {
			t.Errorf("%s: label %q, want %q", tt.name, got, tt.want)
		}
	}

	hook := hookItem(&hookOver{})
	if title := SummarizeHook(&hook).Title; title == "" || title != SummarizeHook(&hook).Name {
		t.Errorf("the hook's title is its name, have %q", title)
	}

	locked := notice("vendor_exit", "")
	locked.Locked = true
	if got := summarizeVendorExit(&locked, vendorClaude); got.LockedLabel != labelLocked {
		t.Errorf("a locked exit has the locked pill: %+v", got)
	}
	open := notice("vendor_exit", "")
	if got := summarizeVendorExit(&open, vendorClaude); got.LockedLabel != "" {
		t.Errorf("an open exit has none: %+v", got)
	}
}

func TestTheOpenPillFollowsTheLink(t *testing.T) {
	t.Parallel()
	good := notice("code_change_published", "Opened a PR")
	good.View.Link = "https://github.com/o/r/pull/1"
	if got := summarizeCodeChange(&good); got.OpenLabel != "Open" || got.Link == "" {
		t.Errorf("a public link has the Open pill: %+v", got)
	}
	bad := notice("code_change_published", "Opened a PR")
	bad.View.Link = "http://localhost/x"
	if got := summarizeCodeChange(&bad); got.OpenLabel != "" || got.Link != "" {
		t.Errorf("a link that may not open has none: %+v", got)
	}
}

func TestTheTurnDiffPillsAndNoteFollowTheFlags(t *testing.T) {
	t.Parallel()
	plain := RowItem{Kind: TurnDiff}
	if got := summarizeTurnDiff(&plain); got.PartialLabel != "" || got.OverlappedLabel != "" || got.FilesNote != "" {
		t.Errorf("no flag, no wording: %+v", got)
	}
	both := RowItem{Kind: TurnDiff, Meta: RowMeta{Status: TurnDiffPartial, Overlapped: true}}
	got := summarizeTurnDiff(&both)
	if got.PartialLabel != "partial" || got.OverlappedLabel != "overlapped" || got.FilesNote != noteFilesShort {
		t.Errorf("both flags: %+v", got)
	}
	only := RowItem{Kind: TurnDiff, Meta: RowMeta{Overlapped: true}}
	if got := summarizeTurnDiff(&only); got.PartialLabel != "" || got.FilesNote != "" || got.OverlappedLabel == "" {
		t.Errorf("overlapped only: %+v", got)
	}
}

func TestAGroupWordsItsFailedCalls(t *testing.T) {
	t.Parallel()
	for failed, want := range map[int64]string{0: "", 1: oneFailed, 12: "12 failed"} {
		if got := failedLabel(failed); got != want {
			t.Errorf("failedLabel(%d) = %q, want %q", failed, got, want)
		}
	}
	b := &rowBuilderT{}
	bad := b.bash("t1")
	bad.Meta.Status = statusFailed
	g := group(t, &project(b.bash("t1"), bad).Rows[0])
	if g.FailedLabel != oneFailed {
		t.Errorf("the group's pill: %q", g.FailedLabel)
	}
}
