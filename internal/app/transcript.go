package app

// The vendor transcript service: it composes internal/transcript's item model
// with internal/vendorstore's journal and the event hub into the per-session
// durable and delta topics, the item write path and the paged reads
// (transcript §5–8, roadmap F9.4b). Owner: application layer. Allowed callers:
// hostapi (F9.9) and application tests.

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"math"
	"slices"
	"sync"
	"sync/atomic"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/remoteimage"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// The per-vendor-session topic names (transcript §6). F9.9 exposes them over
// the Host API; the payload encoding is JSON until then.
const (
	TopicTranscript      = "transcript:"
	TopicTranscriptDelta = "transcript-delta:"
)

// The transcript topic event types.
const (
	EventTranscriptItem  = "transcript.item"
	EventTranscriptState = "transcript.state"
	EventTranscriptDelta = "transcript.delta"
)

// TranscriptDeps are the ports the transcript service needs.
type TranscriptDeps struct {
	Store *vendorstore.Store
	Hub   *EventHub
	Vault *vault.Service
	Clock clock.Clock
	// KnownValues lists the protected values the redactor masks exactly.
	// Stage A wires only the J-04 environment values; no owner can list vault
	// record values or credential tokens yet (roadmap Q-34).
	KnownValues      KnownValues
	WorkItemObserver WorkItemObserver
	Logger           *slog.Logger
}

// SetToolCallObserver wires the team events feed's tool-call observer; nil
// clears it.
func (t *Transcripts) SetToolCallObserver(observe ToolCallObserver) {
	if observe == nil {
		t.toolObserver.Store(nil)
		return
	}
	t.toolObserver.Store(&observe)
}

// ToolCallObserver receives the tool name of every newly recorded tool-call
// item, for the team events feed (FUG-164). It must not block.
type ToolCallObserver func(ctx context.Context, session, tool string)

// SetUsageObserver wires the team usage signal: it is told about every
// committed usage item, new or updated; nil clears it.
func (t *Transcripts) SetUsageObserver(observe UsageObserver) {
	if observe == nil {
		t.usageObserver.Store(nil)
		return
	}
	t.usageObserver.Store(&observe)
}

// UsageObserver receives the session of every committed usage item (FUG-29).
// It must not block.
type UsageObserver func(session string)

// sessionTopics is one registered session: its delta coalescer and the latest
// redacted view published per open item, which the delta topic's snapshot
// serves from memory alone (transcript §6).
type sessionTopics struct {
	mu        sync.Mutex
	views     map[string]transcript.View
	revisions map[string]uint64
	kinds     map[string]transcript.Kind
	// completed is the revision each finished item was pinned at: a view whose base is below it is stale.
	completed map[string]uint64
	// pinned lists the ids in completed, oldest pin first, so the set stays at completedPinCap.
	pinned []string
	// arrival numbers each streaming item in the order its first view arrived; next is the counter.
	arrival map[string]uint64
	// arrivedAt is when each streaming item's first view arrived (host clock): the created time a live-only
	// item shows its clock label from, before it is durable.
	arrivedAt map[string]time.Time
	next      uint64
	coalescer *transcript.DeltaCoalescer
}

// completedPinCap is how many completed pins one session keeps after a prune; the set never holds more than
// twice that. A pin only has to outlast the deltas that were
// already on their way when the item completed, so the newest pins are the ones that matter.
const completedPinCap = 1024

func newSessionTopics() *sessionTopics {
	return &sessionTopics{
		views: map[string]transcript.View{}, revisions: map[string]uint64{}, kinds: map[string]transcript.Kind{},
		completed: map[string]uint64{}, arrival: map[string]uint64{}, arrivedAt: map[string]time.Time{},
	}
}

// pin records that the item completed at revision, dropping the oldest pins past completedPinCap. The caller
// holds st.mu.
func (st *sessionTopics) pin(itemID string, revision uint64) {
	if _, pinned := st.completed[itemID]; pinned {
		// A repeated pin is the newest one: it moves to the end of the pruning order.
		if at := slices.Index(st.pinned, itemID); at >= 0 {
			st.pinned = slices.Delete(st.pinned, at, at+1)
		}
	}
	st.pinned = append(st.pinned, itemID)
	st.completed[itemID] = revision
	// Prune in batches, so the shift is paid once per completedPinCap pins rather than on every one.
	if len(st.pinned) > 2*completedPinCap {
		over := len(st.pinned) - completedPinCap
		for _, id := range st.pinned[:over] {
			delete(st.completed, id)
		}
		st.pinned = append(st.pinned[:0], st.pinned[over:]...)
	}
}

// Transcripts is the vendor transcript read model. Its context is captured in
// the constructor closures and never stored.
type Transcripts struct {
	deps     TranscriptDeps
	redactor *SecretRedactor
	views    *viewCache
	// images fetches the remote images of a session's messages (FUG-549).
	images             *remoteimage.Fetcher
	imageVerdicts      *imageVerdicts
	spawn              func(name string, fn func(context.Context) error) *supervise.Task
	coalescer          func(session string) *transcript.DeltaCoalescer
	beforeSessionEntry func()
	// afterViewGet runs in tests between a view-cache lookup and its use.
	afterViewGet func()
	// afterLiveItems runs in tests after the live views of a rows read were taken.
	afterLiveItems func()
	// textBudget is the bytes of message text one rows response carries; 0 is the projection's default. Tests
	// set it small.
	textBudget    int32
	toolObserver  atomic.Pointer[ToolCallObserver]
	usageObserver atomic.Pointer[UsageObserver]

	mu              sync.Mutex
	sessions        map[string]*sessionTopics
	vaultLocked     bool
	closing         bool
	cancel          context.CancelFunc
	tasksMu         sync.Mutex
	tasks           []*supervise.Task
	unregisterVault func()
	// onPurge runs after a session was purged; the host revokes the
	// session token there.
	onPurge   func(session string)
	closeOnce sync.Once
	closeErr  error
}

// NewTranscripts builds the service and registers its vault lock guard: on
// unlock the redactor rebuilds, on lock the redactor drops its detector and
// every session's deltas stop and its stored views are dropped from memory.
// The context is the caller's base context; the service keeps only its cancel.
func NewTranscripts(ctx context.Context, deps TranscriptDeps) (*Transcripts, error) {
	if deps.Store == nil || deps.Hub == nil || deps.Clock == nil {
		return nil, errcode.New(errcode.InvalidArgument, "store, hub and clock are required")
	}
	base, cancel := context.WithCancel(ctx)
	t := &Transcripts{deps: deps, images: remoteimage.New(&remoteimage.Options{Clock: deps.Clock}), imageVerdicts: newImageVerdicts(deps.Clock), sessions: map[string]*sessionTopics{}, cancel: cancel, views: newViewCache()}
	t.redactor = NewSecretRedactor(base, deps.Vault, deps.KnownValues)
	t.spawn = func(name string, fn func(context.Context) error) *supervise.Task {
		task := supervise.Go(base, name, fn)
		t.tasksMu.Lock()
		t.tasks = append(t.tasks, task)
		t.tasksMu.Unlock()
		return task
	}
	t.coalescer = func(session string) *transcript.DeltaCoalescer {
		return transcript.NewDeltaCoalescer(base, deps.Clock, t.deltaSink(session), t.redactor)
	}
	if deps.Vault != nil {
		t.unregisterVault = deps.Vault.RegisterLockGuard(t.locked)
	}
	return t, nil
}

// RefreshRedactor synchronously rebuilds the transcript SecretRedactor.
func (t *Transcripts) RefreshRedactor(ctx context.Context) {
	if t != nil && t.redactor != nil {
		t.redactor.RefreshSync(ctx)
	}
}

// AddEphemeralSecret feeds a one-time secret value into the transcript SecretRedactor.
func (t *Transcripts) AddEphemeralSecret(ctx context.Context, val []byte) {
	if t != nil && t.redactor != nil {
		t.redactor.AddEphemeral(ctx, val)
	}
}

// RedactString masks known vault secrets and token patterns in s.
func (t *Transcripts) RedactString(s string) string {
	if t == nil || t.redactor == nil {
		return s
	}
	return t.redactor.Redact(s)
}

// locked is the vault guard: it only swaps in-memory state and never blocks.
// The coalescers close on one supervised task because Close flushes at delta
// rate and a guard must be quick.
func (t *Transcripts) locked(snap vault.Snapshot) {
	unlocked := snap.State == vault.StateUnlocked
	if !unlocked {
		// Decrypted views never outlive the unlock that read them.
		t.views.clear()
	}
	t.mu.Lock()
	t.vaultLocked = !unlocked
	if unlocked {
		t.mu.Unlock()
		return
	}
	pending := make([]*sessionTopics, 0, len(t.sessions))
	for session, st := range t.sessions {
		pending = append(pending, st)
		// Preserve the session registration with empty views and nil coalescer so
		// post-unlock resumes do not try to re-register still-live EventHub topics.
		t.sessions[session] = newSessionTopics()
	}
	t.mu.Unlock()
	if len(pending) == 0 {
		return
	}
	t.spawn("app.transcript-lock", func(context.Context) error {
		for _, st := range pending {
			st.mu.Lock()
			co := st.coalescer
			st.mu.Unlock()
			if co != nil {
				if err := co.Close(); err != nil && !errors.Is(err, context.Canceled) {
					slog.Warn("closing a transcript coalescer failed", "err", err.Error())
				}
			}
		}
		return nil
	})
}

// unlocked reports whether protected content may be read or streamed: only an
// unlocked vault counts, so an unknown state fails closed.
func (t *Transcripts) unlocked() bool {
	return t.deps.Vault != nil && t.deps.Vault.Snapshot().State == vault.StateUnlocked
}

// RegisterSession registers the durable and delta topics of one session. It is
// called when the session is created and, through RegisterStoredSessions, at
// startup for every session the store still holds.
func (t *Transcripts) RegisterSession(session string) error {
	t.mu.Lock()
	if _, ok := t.sessions[session]; ok {
		// Another registration is in flight or done; the hub rejects a
		// duplicate, so the first caller owns the result.
		t.mu.Unlock()
		return nil
	}
	st := newSessionTopics()
	t.sessions[session] = st
	t.mu.Unlock()
	if err := t.deps.Hub.RegisterDurable(TopicTranscript+session, &transcriptDurable{t: t, session: session}); err != nil {
		t.dropSessionEntry(session)
		return err
	}
	if err := t.deps.Hub.RegisterEphemeral(TopicTranscriptDelta+session,
		func(_ context.Context) ([]byte, error) { return t.deltaSnapshot(session) },
		defaultEphemeralBufferCap); err != nil {
		t.deps.Hub.Unregister(TopicTranscript + session)
		t.dropSessionEntry(session)
		return err
	}
	return nil
}

// RegisterStoredSessions registers the topics of every session the store still
// holds; called once at startup.
func (t *Transcripts) RegisterStoredSessions(ctx context.Context) error {
	sessions, listErr := t.deps.Store.ListSessions(ctx)
	if listErr != nil {
		return fmt.Errorf("list the vendor sessions: %w", listErr)
	}
	for i := range sessions {
		if err := t.RegisterSession(sessions[i].ID); err != nil {
			return err
		}
	}
	return nil
}

// PurgeSession crypto-shreds the session and unregisters its topics, so a
// purged session's topics are denied afterwards.
func (t *Transcripts) PurgeSession(ctx context.Context, session string) error {
	if err := t.deps.Store.PurgeSession(ctx, session); err != nil {
		return fmt.Errorf("purge the vendor session: %w", err)
	}
	t.UnregisterSession(session)
	if t.onPurge != nil {
		t.onPurge(session)
	}
	return nil
}

// UnregisterSession removes the session's topics — live subscribers end with
// resync_required — and its coalescer and stored views.
func (t *Transcripts) UnregisterSession(session string) {
	t.mu.Lock()
	st := t.sessions[session]
	delete(t.sessions, session)
	t.mu.Unlock()
	t.views.dropSession(session)
	t.imageVerdicts.drop(session)
	t.deps.Hub.Unregister(TopicTranscript + session)
	t.deps.Hub.Unregister(TopicTranscriptDelta + session)
	if st == nil {
		return
	}
	st.mu.Lock()
	co := st.coalescer
	st.coalescer = nil
	st.mu.Unlock()
	if co != nil {
		if err := co.Close(); err != nil && !errors.Is(err, context.Canceled) {
			slog.Warn("closing the transcript coalescer failed", "err", err.Error())
		}
	}
}

func (t *Transcripts) dropSessionEntry(session string) {
	t.mu.Lock()
	delete(t.sessions, session)
	t.mu.Unlock()
}

// sessionEntry returns the session's entry, creating its coalescer when it is
// the first streaming update. Checking the lock state and creating the
// coalescer share t.mu with locked(): locked keeps a placeholder entry without
// a coalescer so EventHub topics stay registered across lock/unlock, so a
// StreamItem that passed unlocked() just before Lock sees vaultLocked or
// !unlocked() under t.mu and returns nil without creating a coalescer on the
// placeholder.
func (t *Transcripts) sessionEntry(session string) *sessionTopics {
	t.mu.Lock()
	defer t.mu.Unlock()
	st, ok := t.sessions[session]
	if !ok || t.closing || t.vaultLocked || !t.unlocked() {
		return nil
	}
	if st.coalescer == nil {
		st.coalescer = t.coalescer(session)
	}
	return st
}

func (t *Transcripts) coalescerOf(st *sessionTopics) *transcript.DeltaCoalescer {
	st.mu.Lock()
	defer st.mu.Unlock()
	return st.coalescer
}

// Close unregisters the vault guard, closes every session's topics and
// coalescers, then cancels the base context and waits for the supervised
// tasks. It is idempotent.
func (t *Transcripts) Close() error {
	t.closeOnce.Do(func() {
		if t.unregisterVault != nil {
			t.unregisterVault()
		}
		t.mu.Lock()
		t.closing = true
		pending := t.sessions
		t.sessions = map[string]*sessionTopics{}
		t.mu.Unlock()
		for session := range pending {
			t.deps.Hub.Unregister(TopicTranscript + session)
			t.deps.Hub.Unregister(TopicTranscriptDelta + session)
		}
		for _, st := range pending {
			st.mu.Lock()
			co := st.coalescer
			st.coalescer = nil
			st.mu.Unlock()
			if co != nil {
				if err := co.Close(); err != nil && !errors.Is(err, context.Canceled) {
					// A coalescer whose caller context already ended stopped
					// cleanly; only a real failure joins the Close error.
					t.closeErr = errors.Join(t.closeErr, err)
				}
			}
		}
		t.cancel()
		t.closeErr = errors.Join(t.closeErr, t.redactor.Close())
		t.closeErr = errors.Join(t.closeErr, t.waitTasks())
	})
	return t.closeErr
}

// waitTasks waits for the supervised tasks, re-checking for tasks spawned
// while waiting (a lock may land as Close runs).
func (t *Transcripts) waitTasks() error {
	var waitErr error
	for {
		t.tasksMu.Lock()
		tasks := t.tasks
		t.tasks = nil
		t.tasksMu.Unlock()
		if len(tasks) == 0 {
			return waitErr
		}
		for _, task := range tasks {
			if err := task.Wait(); err != nil {
				waitErr = errors.Join(waitErr, err)
			}
		}
	}
}

// storeSeq converts the store's committed sequence to the hub's sequence
// type. Store sequences are positive by the schema CHECK; a negative value is
// a store violation the caller refuses.
func storeSeq(n int64) (EventSeq, error) {
	if n < 0 {
		return 0, errcode.New(errcode.Internal, "negative vendor sequence")
	}
	return EventSeq(n), nil
}

// storeCursor converts a hub sequence to the store's cursor type.
func storeCursor(seq EventSeq) (int64, error) {
	if seq > math.MaxInt64 {
		return 0, errcode.New(errcode.Internal, "vendor sequence out of range")
	}
	return int64(seq), nil
}

// storeRevision converts a stored revision to the hub's revision type; the
// schema CHECK keeps revisions positive.
func storeRevision(n int64) (uint64, error) {
	if n < 0 {
		return 0, errcode.New(errcode.Internal, "negative vendor item revision")
	}
	return uint64(n), nil
}

// expectedRevision converts a transcript revision to the store's expected
// revision.
func expectedRevision(n uint64) (int64, error) {
	if n > math.MaxInt64 {
		return 0, errcode.New(errcode.Internal, "transcript revision out of range")
	}
	return int64(n), nil
}
