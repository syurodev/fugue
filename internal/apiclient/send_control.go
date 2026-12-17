package apiclient

import (
	"context"
	"errors"
	"strings"
	"sync/atomic"
	"time"

	"github.com/syurodev/fugue/internal/environments"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

func effectiveTimeout(caller CallerKind, settings *HTTPSettings) time.Duration {
	switch caller {
	case CallerUser:
		secs := DefaultRequestTimeoutSeconds
		if settings != nil && settings.TimeoutSeconds > 0 {
			secs = settings.TimeoutSeconds
		}
		if secs > MaxUserRequestTimeoutSeconds {
			secs = MaxUserRequestTimeoutSeconds
		}
		return time.Duration(secs) * time.Second
	case CallerAgent:
		return DefaultRequestTimeoutSeconds * time.Second
	default:
		return DefaultRequestTimeoutSeconds * time.Second
	}
}

func (s *Service) startExchangeTimer(ctx context.Context, timeout time.Duration, timedOut *atomic.Bool, cancel context.CancelFunc) func() {
	timer := s.clk.NewTimer(timeout)
	done := make(chan struct{})
	task := supervise.Go(ctx, "apiclient-exchange-timer", func(tctx context.Context) error {
		select {
		case <-timer.C():
			timedOut.Store(true)
			cancel()
		case <-done:
		case <-tctx.Done():
		}
		return nil
	})
	return func() {
		timer.Stop()
		close(done)
		task.Stop()
		if err := task.Wait(); err != nil {
			s.logger.WarnContext(ctx, "apiclient exchange timer exited with error", "error", err)
		}
	}
}

func (s *Service) acquireSendSlot(workspaceID, exID string, cancel context.CancelFunc) error {
	s.sendMu.Lock()
	defer s.sendMu.Unlock()
	if s.wsInflight[workspaceID] >= MaxConcurrentSendsPerWS {
		return errcode.New(errcode.APIClientLimitExceeded, "maximum concurrent sends (8) reached for workspace")
	}
	s.wsInflight[workspaceID]++
	s.exchanges[exID] = cancel
	return nil
}

func (s *Service) releaseSendSlot(workspaceID, exID string) {
	s.sendMu.Lock()
	defer s.sendMu.Unlock()
	delete(s.exchanges, exID)
	if n := s.wsInflight[workspaceID]; n <= 1 {
		delete(s.wsInflight, workspaceID)
	} else {
		s.wsInflight[workspaceID] = n - 1
	}
}

// Cancel stops an active exchange immediately. Returns true if found.
func (s *Service) Cancel(exchangeID string) bool {
	s.sendMu.Lock()
	cancel, ok := s.exchanges[exchangeID]
	s.sendMu.Unlock()
	if ok && cancel != nil {
		cancel()
	}
	return ok
}

// ClearCookies clears in-memory cookies for (workspaceID, envName). An empty
// envName clears all environments for workspaceID.
func (s *Service) ClearCookies(workspaceID, envName string) {
	s.cookies.clear(workspaceID, envName)
}

// OnVaultLock cancels every in-flight exchange and clears all in-memory
// cookies, save grants, and warning confirmation tokens.
func (s *Service) OnVaultLock() {
	s.cookies.clearAll()
	s.grants.clear()
	s.warnTokens.clear()
	s.sendMu.Lock()
	cancels := make([]context.CancelFunc, 0, len(s.exchanges))
	for _, fn := range s.exchanges {
		if fn != nil {
			cancels = append(cancels, fn)
		}
	}
	s.sendMu.Unlock()
	for _, fn := range cancels {
		fn()
	}
}

// OnVaultUnlock triggers background retention pruning when the vault unlocks.
func (s *Service) OnVaultUnlock() {
	if s.db != nil && s.goTask != nil {
		s.pruneOnUnlock()
	}
}

// Close cancels in-flight exchanges, clears in-memory state, and stops
// background retention tasks.
func (s *Service) Close() {
	s.stopOnce.Do(func() {
		if s.stopped != nil {
			close(s.stopped)
		}
	})
	s.OnVaultLock()
	s.retentionMu.Lock()
	s.isStopped = true
	tasks := append([]*supervise.Task(nil), s.retentionTasks...)
	s.retentionTasks = nil
	s.retentionMu.Unlock()
	for _, t := range tasks {
		if t == nil {
			continue
		}
		t.Stop()
		if err := t.Wait(); err != nil && !errors.Is(err, context.Canceled) {
			s.logger.Warn("apiclient retention task stopped with error", "code", string(errcode.CodeOf(err)))
		}
	}
}

// ListSecretBindings lists approved AC-21 secret bindings from app state.
func (s *Service) ListSecretBindings(ctx context.Context, workspaceID, rootName, envName string) ([]SecretBinding, error) {
	if s.secretBindings == nil {
		return nil, errcode.New(errcode.Unavailable, "secret binding store is unavailable")
	}
	out, err := s.secretBindings.ListSecretBindings(ctx, workspaceID, rootName, envName)
	if err != nil {
		return nil, errcode.Wrap(errcode.CodeOf(err), "list secret bindings", err)
	}
	return out, nil
}

// ApproveSecretBinding records user approval for one AC-21 secret binding.
func (s *Service) ApproveSecretBinding(ctx context.Context, b *SecretBinding) error {
	if s.secretBindings == nil {
		return errcode.New(errcode.Unavailable, "secret binding store is unavailable")
	}
	if b == nil || b.WorkspaceID == "" || b.EnvironmentName == "" || b.VariableName == "" || b.SecretRef == "" {
		return errcode.New(errcode.InvalidArgument, "workspace_id, environment_name, variable_name and secret_ref are required")
	}
	if err := s.secretBindings.ApproveSecretBinding(ctx, b); err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "approve secret binding", err)
	}
	return nil
}

func writeWarnings(env *Environment, label, method string) []WarningItem {
	if isSafeMethod(method) {
		return nil
	}
	if env != nil && env.WarnBeforeProdWrites != nil && !*env.WarnBeforeProdWrites {
		return nil
	}
	if !isProdOrUnknownLabel(label) {
		return nil
	}
	displayLabel := label
	if displayLabel == "" {
		displayLabel = "unknown"
	}
	return []WarningItem{{
		Code:       "prod_write",
		Message:    "write method " + strings.ToUpper(method) + " targeting " + displayLabel + " environment",
		CanDisable: true,
	}}
}

func isSafeMethod(method string) bool {
	switch strings.ToUpper(strings.TrimSpace(method)) {
	case "GET", "HEAD", "OPTIONS":
		return true
	default:
		return false
	}
}

func isProdOrUnknownLabel(label string) bool {
	switch strings.ToLower(strings.TrimSpace(label)) {
	case environments.TagDev, environments.TagUat, environments.TagStg:
		return false
	default:
		return true
	}
}
