package claude

import (
	"context"
	"errors"
	"log/slog"

	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendor"
)

func (s *Session) runReader(ctx context.Context, initCh chan<- *Init, ctrlCh chan<- *ControlResponse, readerErrCh chan<- error) {
	defer close(s.readerDoneCh)
	defer s.closeObservations()

	initReported := false
	lineNum := 0

	for {
		lineNum++
		line, err := s.proc.Stdout().ReadLine()
		if err != nil {
			s.handleReaderError(ctx, err, initReported, readerErrCh)
			s.flushOnExit()
			return
		}
		frameType := vendor.JSONFrameType(line)
		logFrame(ctx, s, "stdout", frameType, line)

		obs, normErr := s.normalizer.Normalize(line)
		if normErr != nil {
			slog.DebugContext(ctx, "claude reader: normalize event ignored",
				"session_id", s.sessionID,
				"line_number", lineNum,
				"error", normErr)
			continue
		}
		if label, ok := vendor.UnsupportedNoticeLabel(obs.Records); ok {
			vendor.LogUnsupportedEvent(ctx, s.logger, s.sessionID, "claude", label)
		}

		s.handleObservation(&obs, &initReported, initCh, ctrlCh)
		s.observeTitleFlow(ctx, &obs)

		select {
		case s.obsCh <- obs:
		case <-s.closeNotify:
			s.drainStdout()
			return
		}
	}
}

// drainStdout reads and discards stdout until the stream ends. A reader that
// leaves on closure with output unread never observes the end of the stream,
// so Stop's pipe settle would wait for an EOF no one reads: forever on a fake
// clock, a full settle timeout and a pipe_held_open proof on the real one.
// Stop kills the process, so the stream ends and the drain returns.
func (s *Session) drainStdout() {
	for {
		if _, err := s.proc.Stdout().ReadLine(); err != nil {
			return
		}
	}
}

func (s *Session) handleReaderError(ctx context.Context, err error, initReported bool, readerErrCh chan<- error) {
	s.mu.Lock()
	if errors.Is(err, process.ErrFrameTooLarge) {
		s.fatalErr = process.ErrFrameTooLarge
	}
	s.state = stateClosed
	if s.turnDoneCh != nil {
		close(s.turnDoneCh)
		s.turnDoneCh = nil
	}
	s.mu.Unlock()
	s.normalizer.clearInboundSuggestions()

	if !initReported {
		select {
		case readerErrCh <- err:
		default:
		}
	}

	if errors.Is(err, process.ErrFrameTooLarge) {
		if _, stopErr := s.proc.Stop(context.WithoutCancel(ctx)); stopErr != nil {
			slog.WarnContext(ctx, "claude reader: stop after frame too large failed", "session_id", s.sessionID, "error", stopErr)
		}
	}
}

func (s *Session) handleObservation(obs *Observation, initReported *bool, initCh chan<- *Init, ctrlCh chan<- *ControlResponse) {
	if obs.Init != nil {
		s.setMode(obs.Init.PermissionMode)
	}
	if obs.Init != nil && !*initReported {
		*initReported = true
		select {
		case initCh <- obs.Init:
		default:
		}
	}

	// The answer to the initialize control request written at spawn completes
	// the handshake; answers to other requests (interrupt) and late arrivals
	// after the handshake are dropped here by the non-blocking send.
	if obs.ControlResponse != nil {
		s.ackEcho(obs.ControlResponse.RequestID)
		s.routeControlResponse(obs)
	}
	if obs.CancelledRequestID != "" {
		s.withdrawControl(obs.CancelledRequestID)
	}
	if obs.ControlResponse != nil && obs.ControlResponse.RequestID == s.initRequestID {
		s.setMode(obs.PermissionMode)
		select {
		case ctrlCh <- obs.ControlResponse:
		default:
		}
	}

	s.closeTurnOnEnd(obs)
}

// closeTurnOnEnd marks the running turn done when its own turn end arrives.
func (s *Session) closeTurnOnEnd(obs *Observation) {
	if obs.TurnEnd == nil {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.state != stateRunning || obs.TurnEnd.TurnID != s.currentTurn {
		return
	}
	s.state = stateReady
	s.currentTurn = ""
	if s.turnDoneCh != nil {
		close(s.turnDoneCh)
		s.turnDoneCh = nil
	}
}

// flushOnExit hands the actor what the normalizer still holds when the stream
// ends: hooks that never answered, and the cleared live activity. The actor
// stores the items on the turn that was running (vendor-runtime §5.1.1).
func (s *Session) flushOnExit() {
	obs := s.normalizer.Finish()
	if len(obs.Records) == 0 && len(obs.Updates) == 0 && obs.Activity == nil {
		return
	}
	select {
	case s.obsCh <- obs:
	case <-s.closeNotify:
	}
}
