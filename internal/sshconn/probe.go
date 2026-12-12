package sshconn

import (
	"context"
	"errors"
	"sync"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// TestResult is the outcome of Test. When the attempt failed, Failed is the
// step event that failed, with its code and any host key fingerprints.
type TestResult struct {
	OK       bool
	Failed   *StepEvent
	Warnings []string
}

// Test connects to the configuration the way Forward does, through its jump,
// reports each step to emit as it runs, opens one session channel to prove the
// server accepts channels, and closes everything (ssh.mdx §8). A failed step
// is a result, not an error: an error means the configuration could not be
// loaded. The channel is opened with no request, so no pty and no agent
// forwarding are ever asked for (SSH-07).
func (s *Service) Test(ctx context.Context, id, workspaceID string, emit func(StepEvent)) (TestResult, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return TestResult{}, err
	}
	if _, err := loadVisible(ctx, s.db, id, workspaceID); err != nil {
		return TestResult{}, err
	}
	kept := make(map[string][]byte)
	defer func() {
		for _, v := range kept {
			clear(v)
		}
	}()
	// A vault lock ends the test at once; the connect below watches ctx.
	ctx, stop := s.cancelOnLock(ctx)
	defer stop()
	var (
		failedMu sync.Mutex
		failed   *StepEvent
	)
	att := &attempt{s: s, kept: kept}
	att.emit = func(e StepEvent) {
		if e.Status == StepFailed {
			failedMu.Lock()
			failed = &e
			failedMu.Unlock()
		}
		if emit != nil {
			emit(e)
		}
	}
	ch, err := att.connect(ctx, id)
	if err == nil {
		defer ch.close()
		err = att.openChannel(ctx, ch)
	}
	res := TestResult{Warnings: att.warned()}
	if err == nil {
		res.OK = true
		return res, nil
	}
	var ce *ConnectError
	if errors.As(err, &ce) {
		failedMu.Lock()
		res.Failed = failed
		failedMu.Unlock()
		return res, nil
	}
	return TestResult{}, err
}

// openChannel is the last step: one session channel, opened and closed.
func (a *attempt) openChannel(ctx context.Context, ch *chain) error {
	a.step(StepChannel, HopTarget, StepRunning)
	_, ph := a.s.startPhase(ctx, ch.client)
	sess, err := ch.client.NewSession()
	timedOut := ph.end()
	if err != nil {
		return a.fail(failure(ctx, StepChannel, HopTarget, errcode.SSHConnectFailed, timedOut))
	}
	closeQuietly(sess)
	a.step(StepChannel, HopTarget, StepOK)
	return nil
}
