package app

// The transcript reads over vendorstore: a paged newest-first transcript and a
// single item with its full stored content, both redacted at the host (TR-10).
// While the vault is locked or its state is unknown the reads return metadata
// only with content_locked set (transcript §6). Owner: application layer.
// Allowed callers: hostapi (F9.9) and application tests.

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"slices"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// defaultPageLimit is the transcript page default (transcript §6).
const defaultPageLimit = 200

// TranscriptMetadata is the public-safe metadata mapped by hostapi.
type TranscriptMetadata = vendorstore.ItemMetadata

// TranscriptKind is the public transcript item kind mapped by hostapi.
type TranscriptKind = transcript.Kind

// TranscriptPageParams are the page request's domain fields. Before zero means
// the newest page; Limit zero uses the default.
type TranscriptPageParams struct {
	Session string
	Before  int64
	Limit   int
}

// TranscriptEntry is one page entry: the item's metadata and its redacted
// display view at its latest revision. Updates never move an item's position.
type TranscriptEntry struct {
	ID            string                   `json:"item_id"`
	TurnID        string                   `json:"turn_id"`
	Kind          transcript.Kind          `json:"kind"`
	Sequence      uint64                   `json:"sequence"`
	Revision      uint64                   `json:"revision"`
	CreatedAt     string                   `json:"created_at"`
	UpdatedAt     string                   `json:"updated_at"`
	Metadata      vendorstore.ItemMetadata `json:"metadata"`
	View          TranscriptView           `json:"view"`
	ContentLocked bool                     `json:"content_locked"`
	TurnOrigin    string                   `json:"turn_origin"`
}

// TranscriptDetail is TranscriptItem's answer: the entry plus the full stored
// content, redacted, when the vault is open.
type TranscriptDetail struct {
	TranscriptEntry
	Content json.RawMessage `json:"content,omitempty"`
}

// TranscriptPage returns one page of items, newest first, each as its redacted
// display view at its latest revision. The bool reports whether older items
// remain past the page: the store is asked for one row beyond the limit, and
// that extra row is dropped from the page.
func (t *Transcripts) TranscriptPage(ctx context.Context, p TranscriptPageParams) ([]TranscriptEntry, bool, error) {
	if p.Before < 0 || p.Limit < 0 {
		return nil, false, errcode.New(errcode.InvalidArgument, "transcript page cursor and limit must not be negative")
	}
	limit := p.Limit
	if limit <= 0 {
		limit = defaultPageLimit
	}
	if limit > 500 {
		limit = 500
	}
	if _, err := t.deps.Store.Snapshot(ctx, p.Session); err != nil {
		return nil, false, transcriptSessionError(err)
	}
	items, err := t.deps.Store.Transcript(ctx, p.Session, p.Before, limit+1)
	if err != nil {
		return nil, false, fmt.Errorf("read the transcript page: %w", err)
	}
	// The store returns oldest first, so the extra row is the first one.
	hasMore := len(items) > limit
	if hasMore {
		items = items[1:]
	}
	// The store returns the page oldest first; the read model is newest first.
	slices.Reverse(items)
	locked := !t.unlocked()
	entries := make([]TranscriptEntry, 0, len(items))
	for i := range items {
		entry, entryErr := t.entryWithView(ctx, p.Session, &items[i], locked)
		if entryErr != nil {
			return nil, false, entryErr
		}
		entries = append(entries, entry)
	}
	return entries, hasMore, nil
}

// TranscriptPageFor applies the Host API principal check before reading.
func (t *Transcripts) TranscriptPageFor(ctx context.Context, principal string, p TranscriptPageParams) ([]TranscriptEntry, bool, error) {
	if !IsLocalPrincipal(principal) {
		return nil, false, errcode.New(errcode.PermissionDenied, "only local principals may read transcripts")
	}
	return t.TranscriptPage(ctx, p)
}

func (t *Transcripts) entryWithView(ctx context.Context, session string, stored *vendorstore.StoredItem, locked bool) (TranscriptEntry, error) {
	entry, err := entryFromStored(stored, locked)
	if err != nil {
		return TranscriptEntry{}, err
	}
	if !locked {
		view, viewErr := t.storedView(ctx, session, stored)
		if viewErr != nil {
			return TranscriptEntry{}, viewErr
		}
		entry.View = view
	}
	return entry, nil
}

// TranscriptItem returns one item at its latest revision with its full stored
// content, redacted, and its display view.
func (t *Transcripts) TranscriptItem(ctx context.Context, session, id string) (TranscriptDetail, error) {
	if _, err := t.deps.Store.Snapshot(ctx, session); err != nil {
		return TranscriptDetail{}, transcriptSessionError(err)
	}
	locked := !t.unlocked()
	stored, err := t.deps.Store.StoredItemMeta(ctx, session, id)
	if err != nil {
		if errors.Is(err, vendorstore.ErrItemNotFound) {
			return TranscriptDetail{}, errcode.New(errcode.TranscriptItemNotFound, "the transcript item does not exist in this session")
		}
		return TranscriptDetail{}, fmt.Errorf("read the transcript item: %w", err)
	}
	entry, entryErr := entryFromStored(&stored, locked)
	if entryErr != nil {
		return TranscriptDetail{}, entryErr
	}
	detail := TranscriptDetail{TranscriptEntry: entry}
	if locked || stored.PayloadID == "" || hidesText(entry.Kind, &stored.Metadata) {
		return detail, nil
	}
	data, err := t.deps.Store.OpenPayload(ctx, session, stored.PayloadID)
	if err != nil {
		return TranscriptDetail{}, fmt.Errorf("open the transcript content: %w", err)
	}
	kind := transcript.Kind(stored.Kind)
	content, err := decodeContent(kind, data)
	if err != nil {
		return TranscriptDetail{}, err
	}
	// The view is built first: it redacts the full fields before shortening,
	// and the detail content is masked separately per field (TR-10).
	detail.View = buildItemView(content, kind, t.redactor)
	encoded, err := json.Marshal(redactContent(content, t.redactor))
	if err != nil {
		return TranscriptDetail{}, errcode.Wrap(errcode.Internal, "encode the transcript item", err)
	}
	detail.Content = encoded
	return detail, nil
}

// LatestRedactedPlan returns the latest plan item's metadata and redacted
// PlanContent for session when the vault is unlocked.
func (t *Transcripts) LatestRedactedPlan(ctx context.Context, session string) (vendorstore.StoredItem, transcript.PlanContent, bool, error) {
	if !t.unlocked() {
		return vendorstore.StoredItem{}, transcript.PlanContent{}, false, nil
	}
	st, payload, found, err := t.deps.Store.LatestPlanItem(ctx, session)
	if err != nil {
		return vendorstore.StoredItem{}, transcript.PlanContent{}, false, fmt.Errorf("latest plan item: %w", err)
	}
	if !found {
		return vendorstore.StoredItem{}, transcript.PlanContent{}, false, nil
	}
	var content transcript.PlanContent
	if len(payload) > 0 {
		decoded, decErr := decodeContent(transcript.Plan, payload)
		if decErr != nil {
			return vendorstore.StoredItem{}, transcript.PlanContent{}, false, decErr
		}
		redacted, ok := redactContent(decoded, t.redactor).(transcript.PlanContent)
		if !ok {
			return vendorstore.StoredItem{}, transcript.PlanContent{}, false, errcode.New(errcode.Internal, "unexpected redacted plan content type")
		}
		content = redacted
	}
	return st, content, true, nil
}

// TranscriptItemFor applies the Host API principal check before reading.
func (t *Transcripts) TranscriptItemFor(ctx context.Context, principal, session, id string) (TranscriptDetail, error) {
	if !IsLocalPrincipal(principal) {
		return TranscriptDetail{}, errcode.New(errcode.PermissionDenied, "only local principals may read transcripts")
	}
	return t.TranscriptItem(ctx, session, id)
}

func entryFromStored(stored *vendorstore.StoredItem, locked bool) (TranscriptEntry, error) {
	sequence, err := storeRevision(stored.Sequence)
	if err != nil {
		return TranscriptEntry{}, err
	}
	revision, err := storeRevision(stored.Revision)
	if err != nil {
		return TranscriptEntry{}, err
	}
	return TranscriptEntry{
		ID:            stored.ID,
		TurnID:        stored.TurnID,
		Kind:          transcript.Kind(stored.Kind),
		Sequence:      sequence,
		Revision:      revision,
		CreatedAt:     stored.CreatedAt,
		UpdatedAt:     stored.UpdatedAt,
		Metadata:      stored.Metadata,
		ContentLocked: locked,
		TurnOrigin:    stored.TurnOrigin,
	}, nil
}

func transcriptSessionError(err error) error {
	if errors.Is(err, vendorstore.ErrSessionNotFound) {
		return errcode.New(errcode.TranscriptSessionNotFound, "the transcript session does not exist")
	}
	return fmt.Errorf("read the transcript session: %w", err)
}

// SubagentItems returns the session's newest stored Subagent items as the
// vendor adapter built them, so a resumed session can reopen one a later
// SendMessage brings back (FUG-333). Content is read only while the vault is
// open; locked, it returns nothing.
func (t *Transcripts) SubagentItems(ctx context.Context, session string, limit int) ([]transcript.Item, error) {
	if !t.unlocked() {
		return nil, nil
	}
	stored, err := t.deps.Store.SubagentItems(ctx, session, limit)
	if err != nil {
		return nil, fmt.Errorf("read the stored subagents: %w", err)
	}
	items := make([]transcript.Item, 0, len(stored))
	for i := range stored {
		item, ok, itemErr := t.subagentItem(ctx, session, &stored[i])
		if itemErr != nil {
			// One unreadable payload only costs the reopen of that subagent.
			t.logSubagentSkipped(ctx, session, itemErr)
			continue
		}
		if ok {
			items = append(items, item)
		}
	}
	return items, nil
}

// subagentItem rebuilds one stored subagent. The store counts a revision from
// one where the adapter counts from zero. A subagent the vendor never started
// has no task id, so no resume can name it.
func (t *Transcripts) subagentItem(ctx context.Context, session string, stored *vendorstore.StoredItem) (transcript.Item, bool, error) {
	if stored.Metadata.TaskID == "" || stored.Revision < 1 || stored.PayloadID == "" {
		return transcript.Item{}, false, nil
	}
	data, err := t.deps.Store.OpenPayload(ctx, session, stored.PayloadID)
	if err != nil {
		return transcript.Item{}, false, fmt.Errorf("open the stored subagent content: %w", err)
	}
	content, err := decodeContent(transcript.Subagent, data)
	if err != nil {
		return transcript.Item{}, false, err
	}
	meta := stored.Metadata
	return transcript.Item{
		ID: stored.ID, SessionID: session, TurnID: stored.TurnID, Kind: transcript.Subagent,
		Revision: uint64(stored.Revision - 1),
		Metadata: transcript.SubagentMetadata{
			Status: meta.Status, TaskID: meta.TaskID, ToolName: meta.Tool, Steps: int(meta.StepCount),
			Duration: time.Duration(meta.DurationMillis) * time.Millisecond, Background: meta.Background, ModelID: meta.Model,
		},
		Content: content,
	}, true, nil
}

func (t *Transcripts) logSubagentSkipped(ctx context.Context, session string, err error) {
	logger := t.deps.Logger
	if logger == nil {
		logger = slog.Default()
	}
	logger.DebugContext(ctx, "resume: a stored subagent could not be read and was skipped",
		"session_id", session, "code", errcode.CodeOf(err))
}
