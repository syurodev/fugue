package app

// The windows of the rows projection: which stored items one response covers. A window always starts at the
// start of a turn, found from metadata alone (no view is decoded to find it), so a group, a fold and a footer
// are never cut; only a turn longer than rowsWindowCap is cut, and the response then says so.

import (
	"context"
	"fmt"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// rowsRead is the stored items one response covers, oldest first.
type rowsRead struct {
	items []vendorstore.StoredItem
	// hasMore is true while older items remain; atTail is true when nothing newer than the window exists.
	hasMore, atTail bool
	// partial is true when the window starts inside a turn; headID is then the item that truly starts the
	// work group the cut ran through, when there is one.
	partial bool
	headID  string
}

// readRows reads the window the request asks for and cuts it to the cap.
func (t *Transcripts) readRows(ctx context.Context, p *TranscriptRowsParams) (rowsRead, error) {
	var read rowsRead
	var err error
	if p.TurnOfSequence > 0 {
		read, err = t.readTurn(ctx, p.Session, p.TurnOfSequence)
	} else {
		read, err = t.readTail(ctx, p)
	}
	if err != nil {
		return rowsRead{}, err
	}
	return capWindow(read), nil
}

// readTail reads the newest window that satisfies the request (the newest limit items before the cursor, or
// every item from the turn of From) and grows it older to the start of a turn.
func (t *Transcripts) readTail(ctx context.Context, p *TranscriptRowsParams) (rowsRead, error) {
	limit := p.Limit
	if limit <= 0 {
		limit = defaultPageLimit
	}
	limit = min(limit, 500)
	before := p.Before
	if p.From > 0 {
		before = 0
	}
	read := rowsRead{atTail: before == 0}
	for {
		size := rowsChunk
		if p.From == 0 && len(read.items) < limit {
			size = limit - len(read.items)
		}
		older, err := t.deps.Store.Transcript(ctx, p.Session, before, size)
		if err != nil {
			return rowsRead{}, fmt.Errorf("read the transcript window: %w", err)
		}
		if len(older) == 0 {
			return read, nil
		}
		read.items = append(older, read.items...)
		before = read.items[0].Sequence
		if start, ok := alignedStart(read.items, limit, p.From); ok && start > 0 {
			read.items, read.hasMore = read.items[start:], true
			return read, nil
		}
	}
}

// alignedStart is where the window starts once it satisfies the request and begins at the start of a turn:
// the newest limit items, or every item from the sequence from, grown older to the turn boundary. ok is
// false while the window is still short of that.
func alignedStart(window []vendorstore.StoredItem, limit int, from uint64) (int, bool) {
	start := -1
	for i := len(window) - 1; i >= 0 && start < 0; i-- {
		if from > 0 && seqOf(window[i].Sequence) <= from || from == 0 && len(window)-i >= limit {
			start = i
		}
	}
	if start < 0 {
		return 0, false
	}
	for start > 0 && window[start-1].TurnID == window[start].TurnID {
		start--
	}
	return start, true
}

// readTurn reads every item of the turn that holds the item at sequence.
func (t *Transcripts) readTurn(ctx context.Context, session string, sequence uint64) (rowsRead, error) {
	cursor, err := expectedRevision(sequence)
	if err != nil {
		return rowsRead{}, err
	}
	at, err := t.deps.Store.Transcript(ctx, session, cursor+1, 1)
	if err != nil {
		return rowsRead{}, fmt.Errorf("read the transcript turn: %w", err)
	}
	if len(at) == 0 || seqOf(at[0].Sequence) != sequence {
		return rowsRead{}, errcode.New(errcode.TranscriptItemNotFound, "no transcript item has this sequence")
	}
	turn := at[0].TurnID
	read := rowsRead{items: at}
	if read.hasMore, err = t.growTurnOlder(ctx, session, turn, &read); err != nil {
		return rowsRead{}, err
	}
	if read.atTail, err = t.growTurnNewer(ctx, session, turn, &read); err != nil {
		return rowsRead{}, err
	}
	return read, nil
}

// growTurnOlder prepends the turn's older items and reports whether items of another turn lie before them.
func (t *Transcripts) growTurnOlder(ctx context.Context, session, turn string, read *rowsRead) (bool, error) {
	for {
		older, err := t.deps.Store.Transcript(ctx, session, read.items[0].Sequence, rowsChunk)
		if err != nil {
			return false, fmt.Errorf("read the transcript turn: %w", err)
		}
		if len(older) == 0 {
			return false, nil
		}
		cut := len(older)
		for cut > 0 && older[cut-1].TurnID == turn {
			cut--
		}
		read.items = append(older[cut:], read.items...)
		if cut > 0 {
			return true, nil
		}
	}
}

// growTurnNewer appends the turn's newer items and reports whether the turn runs to the session's tail.
func (t *Transcripts) growTurnNewer(ctx context.Context, session, turn string, read *rowsRead) (bool, error) {
	for {
		newer, err := t.deps.Store.TranscriptAfter(ctx, session, read.items[len(read.items)-1].Sequence, rowsChunk)
		if err != nil {
			return false, fmt.Errorf("read the transcript turn: %w", err)
		}
		if len(newer) == 0 {
			return true, nil
		}
		take := 0
		for take < len(newer) && newer[take].TurnID == turn {
			take++
		}
		read.items = append(read.items, newer[:take]...)
		if take < len(newer) {
			return false, nil
		}
	}
}

// capWindow cuts a window longer than rowsWindowCap to its newest items. The cut is partial when it runs
// through a turn; the group it splits keeps the key of the item that truly starts it.
func capWindow(read rowsRead) rowsRead {
	if len(read.items) <= rowsWindowCap {
		return read
	}
	cut := len(read.items) - rowsWindowCap
	older := read.items[:cut]
	read.items, read.hasMore = read.items[cut:], true
	turn := read.items[0].TurnID
	if older[len(older)-1].TurnID != turn {
		return read
	}
	read.partial = true
	first := len(older)
	for first > 0 && older[first-1].TurnID == turn {
		first--
	}
	heads := make([]transcript.RowItem, 0, len(older)-first)
	for i := first; i < len(older); i++ {
		heads = append(heads, transcript.RowItem{ID: older[i].ID, TurnID: older[i].TurnID, Kind: transcript.Kind(older[i].Kind), Meta: rowMetaOf(&older[i].Metadata)})
	}
	read.headID = transcript.GroupHead(heads)
	return read
}
