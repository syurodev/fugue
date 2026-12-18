package app

// The windows of the rows projection: which stored items one response covers. A window always starts at the
// start of a turn, found with one indexed query (the turn's lowest sequence, FUG-397) and never by walking
// back through the items, so a group, a fold and a footer are never cut; only a turn longer than
// rowsWindowCap is cut, and the response then says so.

import (
	"context"
	"fmt"
	"slices"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// rowsRead is the stored items one response covers, oldest first.
type rowsRead struct {
	items []vendorstore.StoredItem
	// hasMore is true while older items remain; atTail is true when nothing newer than the window exists.
	hasMore, atTail bool
	// partial is true when the window starts inside a turn; older then holds that turn's items before the
	// window (metadata only), from which the projection finds the item that truly starts a cut group.
	partial bool
	older   []vendorstore.StoredItem
	// openTail is true when the window's last turn goes on in newer items that are not part of the window.
	openTail bool
}

// readRows reads the window the request asks for, cuts it to the cap and decides what lies around it.
func (t *Transcripts) readRows(ctx context.Context, p *TranscriptRowsParams) (rowsRead, error) {
	var read rowsRead
	var start int64
	var err error
	if p.TurnOfSequence > 0 {
		read, start, err = t.readTurn(ctx, p.Session, p.TurnOfSequence)
	} else {
		read, start, err = t.readTail(ctx, p)
	}
	if err != nil || len(read.items) == 0 {
		return read, err
	}
	if len(read.items) > rowsWindowCap {
		read.items, start = read.items[len(read.items)-rowsWindowCap:], -1
		read.hasMore = true
	}
	if err = t.frameOlder(ctx, p.Session, &read, start); err != nil {
		return rowsRead{}, err
	}
	if !read.atTail && p.TurnOfSequence == 0 {
		// The window ends before the tail: its last turn goes on in the next page when the next item is of it.
		last := read.items[len(read.items)-1]
		newer, afterErr := t.deps.Store.TranscriptAfter(ctx, p.Session, last.Sequence, 1)
		if afterErr != nil {
			return rowsRead{}, fmt.Errorf("read the transcript window: %w", afterErr)
		}
		read.openTail = len(newer) > 0 && newer[0].TurnID == last.TurnID
	}
	return read, nil
}

// frameOlder finds whether older items remain and, when the window's first turn is cut, that turn's earlier
// items. start is the first sequence of the first turn when the read already knows it, else -1.
func (t *Transcripts) frameOlder(ctx context.Context, session string, read *rowsRead, start int64) error {
	first := &read.items[0]
	if !read.hasMore {
		older, err := t.deps.Store.Transcript(ctx, session, first.Sequence, 1)
		if err != nil {
			return fmt.Errorf("read the transcript window: %w", err)
		}
		read.hasMore = len(older) > 0
	}
	if !read.hasMore {
		return nil
	}
	if start < 0 {
		var err error
		if start, err = t.turnStart(ctx, session, first.TurnID); err != nil {
			return err
		}
	}
	if start >= first.Sequence {
		return nil
	}
	earlier, err := t.deps.Store.TranscriptRange(ctx, session, start, first.Sequence, rowsWindowCap)
	if err != nil {
		return fmt.Errorf("read the cut turn: %w", err)
	}
	// Only the items of the cut turn count; another turn's items in between are not its head.
	read.older = slices.DeleteFunc(earlier, func(item vendorstore.StoredItem) bool { return item.TurnID != first.TurnID })
	read.partial = true
	return nil
}

// tailLimit is the number of items a request without From asks for.
func tailLimit(p *TranscriptRowsParams) int {
	limit := p.Limit
	if limit <= 0 {
		limit = defaultPageLimit
	}
	return min(limit, 500)
}

// readTail reads the newest window that satisfies the request (the newest limit items before the cursor, or
// every item from the turn of From) and grows it older to the start of its first turn. The second result is
// that turn's first sequence, or -1 when it is not known.
func (t *Transcripts) readTail(ctx context.Context, p *TranscriptRowsParams) (rowsRead, int64, error) {
	before := p.Before
	if p.From > 0 {
		before = 0
	}
	read := rowsRead{atTail: before == 0}
	pick, newest, err := t.pickTurnItem(ctx, p, before)
	if err != nil {
		return rowsRead{}, -1, err
	}
	read.items = newest
	if pick == nil {
		// From names no item at or before it: every item counts, up to the cap.
		items, rangeErr := t.deps.Store.TranscriptRange(ctx, p.Session, 0, before, rowsWindowCap)
		if rangeErr != nil {
			return rowsRead{}, -1, fmt.Errorf("read the transcript window: %w", rangeErr)
		}
		read.items = append(items, read.items...)
		return read, -1, nil
	}
	start, err := t.turnStart(ctx, p.Session, pick.TurnID)
	if err != nil {
		return rowsRead{}, -1, err
	}
	// Everything from the turn's start up to the window (From mode: up to the tail), the newest items first
	// when the cap cuts it.
	upTo := before
	if len(newest) > 0 {
		upTo = newest[0].Sequence
	}
	if room := rowsWindowCap - len(newest); room > 0 && (upTo == 0 || start < upTo) {
		older, rangeErr := t.deps.Store.TranscriptRange(ctx, p.Session, start, upTo, room)
		if rangeErr != nil {
			return rowsRead{}, -1, fmt.Errorf("read the transcript window: %w", rangeErr)
		}
		read.items = slices.Concat(older, newest)
	}
	if read.items[0].Sequence != start {
		// The cap cut the read short of the turn's start: the window may begin at the start of a later turn
		// (not cut at all), so frameOlder asks for the real turn of its first item.
		start = -1
	}
	return read, start, nil
}

// pickTurnItem is the item whose turn starts the window: the oldest of the newest limit items before the
// cursor (those items are returned as newest), or, from a sequence, the newest item at or before it.
func (t *Transcripts) pickTurnItem(ctx context.Context, p *TranscriptRowsParams, before int64) (pick *vendorstore.StoredItem, newest []vendorstore.StoredItem, err error) {
	if p.From > 0 {
		at, readErr := t.deps.Store.Transcript(ctx, p.Session, int64(min(p.From, 1<<62))+1, 1)
		if readErr != nil || len(at) == 0 {
			return nil, nil, wrapWindowRead(readErr)
		}
		return &at[0], nil, nil
	}
	newest, err = t.deps.Store.Transcript(ctx, p.Session, before, tailLimit(p))
	if err != nil || len(newest) == 0 {
		return nil, nil, wrapWindowRead(err)
	}
	return &newest[0], newest, nil
}

func wrapWindowRead(err error) error {
	if err == nil {
		return nil
	}
	return fmt.Errorf("read the transcript window: %w", err)
}

// readTurn reads every item of the turn that holds the item at sequence.
func (t *Transcripts) readTurn(ctx context.Context, session string, sequence uint64) (rowsRead, int64, error) {
	cursor, err := expectedRevision(sequence)
	if err != nil {
		return rowsRead{}, -1, err
	}
	at, err := t.deps.Store.Transcript(ctx, session, cursor+1, 1)
	if err != nil {
		return rowsRead{}, -1, fmt.Errorf("read the transcript turn: %w", err)
	}
	if len(at) == 0 || seqOf(at[0].Sequence) != sequence {
		return rowsRead{}, -1, errcode.New(errcode.TranscriptItemNotFound, "no transcript item has this sequence")
	}
	turn := at[0].TurnID
	start, err := t.turnStart(ctx, session, turn)
	if err != nil {
		return rowsRead{}, -1, err
	}
	read := rowsRead{items: at}
	if start < at[0].Sequence {
		older, rangeErr := t.deps.Store.TranscriptRange(ctx, session, start, at[0].Sequence, rowsWindowCap)
		if rangeErr != nil {
			return rowsRead{}, -1, fmt.Errorf("read the transcript turn: %w", rangeErr)
		}
		read.items = append(older, read.items...)
	}
	if read.atTail, err = t.growTurnNewer(ctx, session, turn, &read); err != nil {
		return rowsRead{}, -1, err
	}
	return read, start, nil
}

// turnStart is the lowest sequence of the turn, one indexed read. A turn that holds an item has one.
func (t *Transcripts) turnStart(ctx context.Context, session, turn string) (int64, error) {
	start, found, err := t.deps.Store.TurnStart(ctx, session, turn)
	if err != nil {
		return 0, fmt.Errorf("find the start of the turn: %w", err)
	}
	if !found {
		return 0, errcode.New(errcode.Internal, "a transcript turn that holds an item has no start")
	}
	return start, nil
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

// olderRowItems are the metadata-only projection items of the cut turn's earlier items.
func olderRowItems(older []vendorstore.StoredItem) []transcript.RowItem {
	out := make([]transcript.RowItem, len(older))
	for i := range older {
		out[i] = transcript.RowItem{
			ID: older[i].ID, TurnID: older[i].TurnID, Kind: transcript.Kind(older[i].Kind), Meta: rowMetaOf(&older[i].Metadata),
		}
	}
	return out
}
