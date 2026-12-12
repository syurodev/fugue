package claude

import (
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
)

const (
	statusCompactingLine = `{"type":"system","subtype":"status","status":"compacting","uuid":"s1","session_id":"s"}`
	statusOtherLine      = `{"type":"system","subtype":"status","status":"waiting","uuid":"s2","session_id":"s"}`
)

// onlyUpdate asserts the observation is exactly one valid update.
func onlyUpdate(t *testing.T, obs *Observation) Update {
	t.Helper()
	if len(obs.Records) != 0 || len(obs.Updates) != 1 {
		t.Fatalf("observation = %d records, %d updates; want one update", len(obs.Records), len(obs.Updates))
	}
	up := obs.Updates[0]
	if err := transcript.ValidateUpdate(&up.Before, &up.After); err != nil {
		t.Fatal(err)
	}
	return up
}

func TestRepeatedCompactingStatusIsOneNoticeThatBecomesCompacted(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	first := oneRecord(t, feedRef(t, n, statusCompactingLine))
	if meta, content := hookOf(t, &first); meta.Code != noticeCodeStatus || content.Text != "compacting" {
		t.Fatalf("first = %+v %+v", meta, content)
	}
	for range 2 {
		up := onlyUpdate(t, feedRef(t, n, statusCompactingLine))
		if up.After.ID != first.ID {
			t.Fatalf("heartbeat id = %s, want %s", up.After.ID, first.ID)
		}
	}
	done := onlyUpdate(t, feedRef(t, n, compactBoundaryLine))
	meta, content := hookOf(t, &done.After)
	if done.After.ID != first.ID || done.After.TurnID != first.TurnID || meta.Code != noticeCodeCompacted || content.Text != "Context compacted (27459 tokens before)" {
		t.Fatalf("done = %+v %+v %+v", done.After, meta, content)
	}
	if done.After.Revision != 3 {
		t.Fatalf("revision = %d, want 3", done.After.Revision)
	}
	sum := onlyUpdate(t, feedRef(t, n, summaryLine))
	if got := contentOf[transcript.NoticeContent](t, sum.After.Content); sum.After.ID != first.ID || got.Text != "Context compacted (27459 tokens before)\n\nSummary: example" {
		t.Fatalf("summary update = %+v", sum.After)
	}
}

func TestADifferentStatusAfterCompactingIsANewNotice(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	first := oneRecord(t, feedRef(t, n, statusCompactingLine))
	other := oneRecord(t, feedRef(t, n, statusOtherLine))
	if other.ID == first.ID {
		t.Fatal("a different status must be its own notice")
	}
	// The open status is now "waiting": its repeat revises it.
	if up := onlyUpdate(t, feedRef(t, n, statusOtherLine)); up.After.ID != other.ID {
		t.Fatalf("repeat id = %s", up.After.ID)
	}
}

func TestTwoCompactionsInOneSessionAreTwoRows(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	first := oneRecord(t, feedRef(t, n, statusCompactingLine))
	feedLine(t, n, compactBoundaryLine)
	feedLine(t, n, summaryLine)
	second := oneRecord(t, feedRef(t, n, `{"type":"system","subtype":"status","status":"compacting","uuid":"s3","session_id":"s"}`))
	if second.ID == first.ID {
		t.Fatal("a second compaction must be a second row")
	}
	if up := onlyUpdate(t, feedRef(t, n, compactBoundaryLine)); up.After.ID != second.ID {
		t.Fatalf("second boundary revised %s, want %s", up.After.ID, second.ID)
	}
}

func TestOutputEndsTheStatusSoALaterSameStatusIsANewNotice(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	first := oneRecord(t, feedRef(t, n, statusCompactingLine))
	feedLine(t, n, `{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"hi"}]},"uuid":"a1","session_id":"s"}`)
	// A real frame carries its own uuid, so the new notice gets a new id.
	again := `{"type":"system","subtype":"status","status":"compacting","uuid":"s4","session_id":"s"}`
	if second := oneRecord(t, feedRef(t, n, again)); second.ID == first.ID {
		t.Fatal("a status after output must start a new notice")
	}
}

func TestStreamEndingMidCompactionMarksTheRowNotFinished(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	first := oneRecord(t, feedRef(t, n, statusCompactingLine))
	obs := n.Finish()
	up := onlyUpdate(t, &obs)
	meta, content := hookOf(t, &up.After)
	if up.After.ID != first.ID || meta.Code != noticeCodeCompactFailed || meta.Level != "warning" || content.Text != "Compaction did not finish" {
		t.Fatalf("abandoned = %+v %+v %+v", up.After, meta, content)
	}
	if again := n.Finish(); len(again.Updates) != 0 {
		t.Fatalf("a second Finish must add nothing, got %+v", again.Updates)
	}
}

func TestStreamEndingAfterCompactionOrOtherStatusLeavesRowsAlone(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	feedLine(t, n, statusCompactingLine)
	feedLine(t, n, compactBoundaryLine)
	if obs := n.Finish(); len(obs.Updates) != 0 {
		t.Fatalf("finished compaction updates = %+v", obs.Updates)
	}
	n = normalizerInTurn()
	feedLine(t, n, statusOtherLine)
	if obs := n.Finish(); len(obs.Updates) != 0 {
		t.Fatalf("other status updates = %+v", obs.Updates)
	}
}

// TestReplayingTheCompactionFramesYieldsTheSameSingleItem: a transcript replay
// feeds the recorded frames to a fresh normalizer and must land on the same
// one compaction item, with the same id and final code.
func TestReplayingTheCompactionFramesYieldsTheSameSingleItem(t *testing.T) {
	t.Parallel()
	frames := []string{statusCompactingLine, statusCompactingLine, statusCompactingLine, compactBoundaryLine, summaryLine}
	run := func() (ids map[string]struct{}, code string) {
		n := normalizerInTurn()
		ids = map[string]struct{}{}
		for _, f := range frames {
			obs := feedRef(t, n, f)
			for i := range obs.Records {
				ids[obs.Records[i].ID] = struct{}{}
			}
			for i := range obs.Updates {
				ids[obs.Updates[i].After.ID] = struct{}{}
				meta, _ := hookOf(t, &obs.Updates[i].After)
				code = meta.Code
			}
		}
		return ids, code
	}
	firstIDs, firstCode := run()
	secondIDs, secondCode := run()
	if len(firstIDs) != 1 || firstCode != noticeCodeCompacted {
		t.Fatalf("first replay = %v %q, want one item ending compacted", firstIDs, firstCode)
	}
	if secondCode != firstCode || len(secondIDs) != 1 {
		t.Fatalf("second replay = %v %q, differs from the first", secondIDs, secondCode)
	}
	for id := range firstIDs {
		if _, ok := secondIDs[id]; !ok {
			t.Fatalf("replay ids differ: %v vs %v", firstIDs, secondIDs)
		}
	}
}

// TestCompactionSpanningATurnBoundaryIsStillOneRow: the turn's result frame
// (which releases tool-call state) and a new turn between the status frames
// and compact_boundary leave the one status notice open and revised in place.
func TestCompactionSpanningATurnBoundaryIsStillOneRow(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	first := oneRecord(t, feedRef(t, n, statusCompactingLine))
	feedLine(t, n, unsolicitedResult)
	n.BeginTurn("t2")
	heartbeat := `{"type":"system","subtype":"status","status":"compacting","uuid":"s5","session_id":"s"}`
	if up := onlyUpdate(t, feedRef(t, n, heartbeat)); up.After.ID != first.ID {
		t.Fatalf("heartbeat after the turn end revised %s, want %s", up.After.ID, first.ID)
	}
	done := onlyUpdate(t, feedRef(t, n, compactBoundaryLine))
	if meta, _ := hookOf(t, &done.After); done.After.ID != first.ID || meta.Code != noticeCodeCompacted {
		t.Fatalf("boundary = %+v %+v", done.After, meta)
	}
}
