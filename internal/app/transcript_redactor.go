package app

// The transcript redactor: an app type implementing transcript.Redactor over
// an immutable *secrets.Detector. Owner: application layer. Allowed callers:
// none outside this package.

import (
	"context"
	"fmt"
	"log/slog"
	"sync"
	"sync/atomic"

	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/secrets"
	"github.com/syurodev/fugue/internal/vault"
)

// KnownValues lists the protected values the redactor masks exactly. It is a
// port because no stage-A owner can list vault record values or credential
// tokens yet (roadmap Q-34): stage A masks token patterns and key-name
// assignments, and the composition passes the J-04 environment values it
// holds (EnvKnownValues in the tests pins the mapping until the session
// service lands).
type KnownValues func(ctx context.Context) ([]secrets.KnownValue, error)

// SecretRedactor implements transcript.Redactor over an immutable
// *secrets.Detector. The detector is rebuilt when the vault unlocks or the
// known values change, and dropped when it locks: from that moment masking
// falls back to token patterns and key-name assignments, which need no
// protected input. Rebuilds run on one supervised goroutine because the vault
// guard that triggers them must never block on I/O.
type SecretRedactor struct {
	known KnownValues
	wake  chan struct{}

	// generation moves every time the detector is replaced: a view redacted under an older one is stale.
	generation atomic.Uint64

	mu        sync.Mutex
	detector  *secrets.Detector
	ephemeral []secrets.KnownValue

	task       *supervise.Task
	once       sync.Once
	unregister func()
}

// NewSecretRedactor builds the redactor, registers its vault lock guard and
// starts the rebuild loop. A nil vault never unlocks, so the detector stays
// pattern-only. The context belongs to the supervised loop, never to the
// struct.
func NewSecretRedactor(ctx context.Context, v *vault.Service, known KnownValues) *SecretRedactor {
	r := &SecretRedactor{known: known, wake: make(chan struct{}, 1), detector: &secrets.Detector{}}
	if v != nil {
		r.unregister = v.RegisterLockGuard(func(snap vault.Snapshot) {
			if snap.State == vault.StateUnlocked {
				r.Refresh()
				return
			}
			r.mu.Lock()
			r.detector = &secrets.Detector{}
			r.generation.Add(1)
			r.ephemeral = nil
			r.mu.Unlock()
		})
	}
	r.task = supervise.Go(ctx, "app.transcript-redactor", r.run)
	return r
}

// Refresh schedules a detector rebuild. The vault guard calls it when the
// vault unlocks; owners whose known values change without a vault transition
// call it as well once an owner exists (Q-34).
func (r *SecretRedactor) Refresh() {
	select {
	case r.wake <- struct{}{}:
	default:
	}
}

// Redact masks every detected span of s with a fixed kind marker.
func (r *SecretRedactor) Redact(s string) string {
	r.mu.Lock()
	d := r.detector
	r.mu.Unlock()
	return secrets.Mask(s, d.Find(s))
}

// Close unregisters the vault guard and waits for the rebuild loop.
func (r *SecretRedactor) Close() error {
	r.once.Do(func() {
		if r.unregister != nil {
			r.unregister()
			r.unregister = nil
		}
	})
	if err := r.task.Wait(); err != nil {
		return fmt.Errorf("wait for the transcript redactor: %w", err)
	}
	return nil
}

// run rebuilds the detector on every wake. A failed rebuild keeps the previous
// detector; the next nudge retries.
func (r *SecretRedactor) run(ctx context.Context) error {
	for {
		select {
		case <-ctx.Done():
			return nil
		case <-r.wake:
		}
		if err := r.rebuild(ctx); err != nil {
			slog.Warn("the transcript redactor did not rebuild", "err", err.Error())
		}
	}
}

// RefreshSync rebuilds the detector synchronously so newly added secrets are
// masked immediately before any subsequent transcript or vendor output.
func (r *SecretRedactor) RefreshSync(ctx context.Context) {
	if err := r.rebuild(ctx); err != nil {
		slog.Warn("the transcript redactor did not rebuild", "err", err.Error())
	}
}

// AddEphemeral registers a one-time secret value (>= 8 bytes) in memory for
// immediate transcript redaction and rebuilds the detector synchronously.
func (r *SecretRedactor) AddEphemeral(ctx context.Context, val []byte) {
	if len(val) < 8 {
		return
	}
	const maxEphemeral = 256
	r.mu.Lock()
	if len(r.ephemeral) >= maxEphemeral {
		r.ephemeral = r.ephemeral[1:]
	}
	r.ephemeral = append(r.ephemeral, secrets.KnownValue{Kind: "vault", Value: redact.NewSecret(string(val))})
	r.generation.Add(1)
	r.mu.Unlock()
	r.RefreshSync(ctx)
}

func (r *SecretRedactor) rebuild(ctx context.Context) error {
	var values []secrets.KnownValue
	if r.known != nil {
		var err error
		if values, err = r.known(ctx); err != nil {
			return err
		}
	}
	r.mu.Lock()
	if len(r.ephemeral) > 0 {
		values = append(values, r.ephemeral...)
	}
	r.mu.Unlock()
	detector := secrets.New(values, secrets.Options{})
	r.mu.Lock()
	r.detector = detector
	r.generation.Add(1)
	r.mu.Unlock()
	return nil
}
