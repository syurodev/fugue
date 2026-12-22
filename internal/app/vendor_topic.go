package app

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"sync"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// TopicVendorSessions is the durable session-list topic (Q-58 A): a snapshot
// of every session and its state, then created and state-changed events. The
// sequence is the store's cross-session change journal, so catch-up from a
// cursor survives a host restart. Payloads carry identity and state only.
const TopicVendorSessions = "vendor-sessions"

// The vendor-sessions event types.
const (
	EventVendorSessionCreated      = "vendor_session.created"
	EventVendorSessionStateChanged = "vendor_session.state_changed"
	// EventVendorSessionQueue says a session's prompt queue changed (FUG-414).
	// It carries the session id only, is not journaled and never enters
	// catch-up: a client reads GetComposerState again.
	EventVendorSessionQueue = "vendor_session.queue"
	// EventVendorSessionActivity carries the live activity of a running turn.
	// It is not journaled: it keeps the last committed sequence, never enters
	// catch-up, and a snapshot carries the current value instead.
	EventVendorSessionActivity = "vendor_session.activity"
)

// vendorSessionChange is one event payload.
type vendorSessionChange struct {
	SessionID        string `json:"session_id"`
	State            string `json:"state"`
	WaitingReason    string `json:"waiting_reason,omitempty"`
	CommandsRevision int64  `json:"commands_revision"`
	// PermissionMode is the session's mode when the change committed: the
	// vendor's own name, never free text (vendorstore validates it).
	PermissionMode string `json:"permission_mode,omitempty"`
	// Effort is the session's effort when the change committed; "" is Auto, so
	// it is always present on a journaled change.
	Effort string `json:"effort"`
}

// vendorSessionActivity is the payload of EventVendorSessionActivity.
type vendorSessionActivity struct {
	SessionID            string `json:"session_id"`
	Activity             string `json:"activity,omitempty"`
	ThinkingTokens       int64  `json:"activity_thinking_tokens,omitempty"`
	SubagentParentItemID string `json:"subagent_parent_item_id,omitempty"`
	SubagentEvents       int    `json:"subagent_events,omitempty"`
	BackgroundAgents     int    `json:"background_agents,omitempty"`
}

type vendorSessionsSnapshot struct {
	Sessions []VendorSessionView `json:"sessions"`
}

// vendorSessionsTopic serves snapshot and catch-up from the store and
// publishes committed changes in journal order.
type vendorSessionsTopic struct {
	store     *vendorstore.Store
	hub       *EventHub
	mu        sync.Mutex
	published EventSeq
	// available reads a live session's per-session mode list; set once the
	// sessions exist, before any client can subscribe.
	available func(sessionID string) []string
	// resumable reads the host's resume verdict of a stored session.
	resumable   func(ctx context.Context, info *vendorstore.Session) bool
	resumeBlock func(ctx context.Context, info *vendorstore.Session) string
	// activity reads a live session's in-memory turn activity.
	activity func(sessionID string) vendor.Activity
}

func newVendorSessionsTopic(ctx context.Context, store *vendorstore.Store, hub *EventHub) (*vendorSessionsTopic, error) {
	_, last, err := store.SessionList(ctx)
	if err != nil {
		return nil, fmt.Errorf("read the vendor session journal: %w", err)
	}
	published, err := storeSeq(last)
	if err != nil {
		return nil, err
	}
	t := &vendorSessionsTopic{store: store, hub: hub, published: published}
	if err := hub.RegisterDurable(TopicVendorSessions, t); err != nil {
		return nil, err
	}
	return t, nil
}

// Snapshot answers from one read transaction: the list reflects exactly the
// returned sequence.
func (t *vendorSessionsTopic) Snapshot(ctx context.Context) ([]byte, EventSeq, error) {
	sessions, last, err := t.store.SessionList(ctx)
	if err != nil {
		return nil, 0, fmt.Errorf("read the vendor session list: %w", err)
	}
	seq, err := storeSeq(last)
	if err != nil {
		return nil, 0, err
	}
	snap := vendorSessionsSnapshot{Sessions: make([]VendorSessionView, 0, len(sessions))}
	for i := range sessions {
		view := vendorSessionView(&sessions[i])
		view.Title = t.store.SessionTitle(ctx, &sessions[i])
		if t.available != nil {
			view.AvailablePermissionModes = t.available(view.ID)
		}
		if t.resumable != nil {
			view.Resumable = t.resumable(ctx, &sessions[i])
			view.ResumeBlock = t.resumeBlock(ctx, &sessions[i])
		}
		if t.activity != nil {
			view.setActivity(t.activity(view.ID))
		}
		snap.Sessions = append(snap.Sessions, view)
	}
	payload, err := json.Marshal(snap)
	if err != nil {
		return nil, 0, errcode.Wrap(errcode.Internal, "marshal the vendor sessions snapshot", err)
	}
	return payload, seq, nil
}

// Since maps the change journal onto events. The journal is pruned to its
// newest ChangeJournalRetention rows: a cursor older than the oldest kept row
// is a gap, so catch-up fails with the hidden resync signal (the hub answers
// a snapshot) instead of streaming over silent holes.
func (t *vendorSessionsTopic) Since(ctx context.Context, seq EventSeq) ([]Event, error) {
	cursor, err := storeCursor(seq)
	if err != nil {
		return nil, err
	}
	var out []Event
	for {
		changes, readErr := t.store.SessionChangesSince(ctx, cursor, eventPageLimit)
		if readErr != nil {
			if errors.Is(readErr, vendorstore.ErrChangeCursorTooOld) {
				return nil, ErrEventSeqTooOld
			}
			return nil, fmt.Errorf("read the vendor session changes: %w", readErr)
		}
		for i := range changes {
			event, eventErr := vendorChangeEvent(&changes[i])
			if eventErr != nil {
				return nil, eventErr
			}
			out = append(out, event)
		}
		if len(changes) < eventPageLimit {
			return out, nil
		}
		cursor = changes[len(changes)-1].Sequence
	}
}

func vendorChangeEvent(change *vendorstore.SessionChange) (Event, error) {
	seq, err := storeSeq(change.Sequence)
	if err != nil {
		return Event{}, err
	}
	eventType := EventVendorSessionStateChanged
	if change.Kind == vendorstore.ChangeCreated {
		eventType = EventVendorSessionCreated
	}
	return marshalEvent(eventType, seq, vendorSessionChange{SessionID: change.SessionID, State: change.State, WaitingReason: change.WaitingReason, CommandsRevision: change.Sequence, PermissionMode: change.PermissionMode, Effort: change.Effort})
}

// bind connects the topic to the live sessions it reads and the live activity
// it publishes; the host does it once, before any client can subscribe.
func (t *vendorSessionsTopic) bind(sessions *VendorSessions) {
	t.available = sessions.availablePermissionModes
	t.resumable = sessions.Resumable
	t.resumeBlock = sessions.ResumeBlock
	t.activity = sessions.Activity
	sessions.activity.publish = t.publishActivity
	sessions.prompts.publish = t.publishQueue
}

// publishQueue tells subscribers a session's prompt queue changed. The payload
// names the session only; no prompt text reaches it.
func (t *vendorSessionsTopic) publishQueue(sessionID string) {
	payload, err := json.Marshal(struct {
		SessionID string `json:"session_id"`
	}{sessionID})
	if err != nil {
		return
	}
	t.mu.Lock()
	seq := t.published
	t.mu.Unlock()
	t.hub.PublishLive(TopicVendorSessions, Event{Seq: seq, Type: EventVendorSessionQueue, Key: sessionID, Payload: payload})
}

// publishActivity sends a session's live activity to the subscribers. The
// payload names the session and the state only; the vendor's own text never
// reaches it. A cleared state is the final one for its key and is never
// dropped.
func (t *vendorSessionsTopic) publishActivity(sessionID string, activity vendor.Activity) {
	payload, err := json.Marshal(vendorSessionActivity{
		SessionID:            sessionID,
		Activity:             activity.Name,
		ThinkingTokens:       activity.ThinkingTokens,
		SubagentParentItemID: activity.SubagentParentItemID,
		SubagentEvents:       activity.SubagentEvents,
		BackgroundAgents:     activity.BackgroundAgents,
	})
	if err != nil {
		return
	}
	t.mu.Lock()
	seq := t.published
	t.mu.Unlock()
	t.hub.PublishLive(TopicVendorSessions, Event{
		Seq: seq, Type: EventVendorSessionActivity, Key: sessionID, Payload: payload,
		LatestForKey: activity != (vendor.Activity{}),
	})
}

// notify publishes every committed change not yet published. Commits happen
// before notify runs, so a published event is always durable. When the
// published cursor has fallen behind the journal's retention, the missing rows
// are gone: every live subscriber is ended with resync_required and the cursor
// jumps to the newest committed sequence, so later notifies publish from there.
func (t *vendorSessionsTopic) notify(ctx context.Context) {
	t.mu.Lock()
	defer t.mu.Unlock()
	events, err := t.Since(ctx, t.published)
	if err != nil {
		t.notifyFailed(ctx, err)
		return
	}
	for _, event := range events {
		if _, err := t.hub.Publish(TopicVendorSessions, event); err != nil {
			slog.WarnContext(ctx, "vendor session event publish failed", "error_code", string(errcode.CodeOf(err)))
			return
		}
		t.published = event.Seq
	}
}

// notifyFailed handles a failed catch-up read: a cursor behind the journal's
// retention is a gap the live queue can never fill, so the topic resyncs;
// anything else is logged and retried on the next commit.
func (t *vendorSessionsTopic) notifyFailed(ctx context.Context, err error) {
	if errors.Is(err, ErrEventSeqTooOld) {
		t.resyncBehindCursor(ctx)
		return
	}
	slog.WarnContext(ctx, "reading vendor session changes for publish failed", "error_code", string(errcode.CodeOf(err)))
}

// resyncBehindCursor ends the topic's live subscribers with resync_required
// and advances the published cursor to the newest journal row.
func (t *vendorSessionsTopic) resyncBehindCursor(ctx context.Context) {
	_, last, listErr := t.store.SessionList(ctx)
	if listErr != nil {
		slog.WarnContext(ctx, "reading the vendor session journal after a stale cursor failed",
			"error_code", string(errcode.CodeOf(listErr)))
	} else if seq, seqErr := storeSeq(last); seqErr == nil {
		t.published = seq
	}
	t.hub.ResyncTopic(TopicVendorSessions)
}

// topicNotifyingStore is the actor's store: after a committed creation or
// state change it lets the topic publish, without the actor knowing the topic.
type topicNotifyingStore struct {
	*vendorstore.Store
	topic *vendorSessionsTopic
}

func (s topicNotifyingStore) CreateSession(ctx context.Context, session *vendorstore.Session) error {
	if err := s.Store.CreateSession(ctx, session); err != nil {
		return fmt.Errorf("create vendor session: %w", err)
	}
	s.topic.notify(ctx)
	return nil
}

func (s topicNotifyingStore) Append(ctx context.Context, sessionID string, expected int64, event *vendorstore.Event) (int64, error) {
	next, err := s.Store.Append(ctx, sessionID, expected, event)
	if err != nil {
		return 0, fmt.Errorf("append vendor event: %w", err)
	}
	if event.State != "" || event.Type == vendorstore.VendorSessionClosed {
		s.topic.notify(ctx)
	}
	return next, nil
}
