package claude

// Control frame bookkeeping (FUG-260): which control frames cross the wire in
// both directions (request ids only, at DEBUG), the CLI's own withdrawal of a
// pending request (control_cancel_request), and the echo the CLI gives an
// answer it accepted. An answer that is never echoed is a hung session the
// user must be able to see and stop.

import (
	"context"
	"encoding/json"
	"log/slog"
	"time"

	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	controlCancelFrame = "control_cancel_request"

	// answerEchoTimeout is how long an answered control request may stay
	// without the CLI's echo before the session says so. The CLI echoes an
	// accepted answer within milliseconds.
	answerEchoTimeout = 5 * time.Second

	noticeCodeRequestCancelled     = "request_cancelled"
	noticeCodeAnswerUnacknowledged = "answer_unacknowledged"
)

type wireControlFrameID struct {
	RequestID string `json:"request_id"`
	Response  struct {
		RequestID string `json:"request_id"`
	} `json:"response"`
}

// isControlFrameType reports whether a frame type is one of the control
// frames whose request id is logged.
func isControlFrameType(frameType string) bool {
	return frameType == controlRequestFrame || frameType == controlResponseFrame || frameType == controlCancelFrame
}

// controlFrameID reads the request id of a control frame: the top level of a
// request or cancel, the response body of an answer. It is empty for a frame
// that carries none.
func controlFrameID(raw []byte) string {
	var w wireControlFrameID
	if json.Unmarshal(raw, &w) != nil {
		return ""
	}
	if w.RequestID != "" {
		return w.RequestID
	}
	return w.Response.RequestID
}

// logFrame logs one frame the session wrote or read: the protocol frame with
// its size, and for a control frame its request id too.
func logFrame(ctx context.Context, s *Session, direction, frameType string, raw []byte) {
	vendor.LogProtocolFrame(ctx, s.logger, s.sessionID, direction, frameType, len(raw))
	if isControlFrameType(frameType) {
		vendor.LogControlFrame(ctx, s.logger, s.sessionID, direction, frameType, controlFrameID(raw))
	}
}

// normalizeControlCancel maps the CLI's withdrawal of a pending request: the
// host closes the interaction it relayed and the transcript says so plainly.
// A frame without a request id can close nothing and stays a notice.
func (n *Normalizer) normalizeControlCancel(line []byte, env *envelope) Observation {
	id := controlFrameID(line)
	if id == "" {
		return n.unsupported(env, controlCancelFrame)
	}
	delete(n.inboundSuggestions, id)
	delete(n.inboundAsks, id)
	obs := n.systemNotice(env, noticeLevelInfo, noticeCodeRequestCancelled,
		"Claude cancelled its pending request, so any approval card for it is closed")
	obs.CancelledRequestID = id
	return obs
}

// activeTurnID reads the turn the normalizer attributes new items to.
func (n *Normalizer) activeTurnID() string {
	n.mu.Lock()
	defer n.mu.Unlock()
	return n.currentTurnID()
}

// prepareEcho registers the wait for the echo of the answer about to be
// written for id. It runs before the write because the CLI echoes within
// milliseconds, possibly before the write call returns.
func (s *Session) prepareEcho(id string) chan struct{} {
	acked := make(chan struct{})
	s.mu.Lock()
	if s.echoWaits == nil {
		s.echoWaits = map[string]chan struct{}{}
	}
	s.echoWaits[id] = acked
	s.mu.Unlock()
	return acked
}

// watchEcho waits for the echo of the answer written for id. Without it
// within answerEchoTimeout the CLI did not take the answer: it is logged at
// WARN and shown in the transcript with the Stop the notice offers.
func (s *Session) watchEcho(ctx context.Context, id string, acked <-chan struct{}) {
	// The timer is armed before this returns, not inside the goroutine: the
	// deadline starts when the answer is written, and a clock advanced right
	// after the write must not run ahead of the arming and lose the timeout.
	timer := s.clock.NewTimer(answerEchoTimeout)
	supervise.Go(context.WithoutCancel(ctx), "claude.answer-echo", func(taskCtx context.Context) error {
		defer timer.Stop()
		select {
		case <-acked:
		case <-s.closeNotify:
		case <-timer.C():
			s.reportUnacknowledged(taskCtx, id)
		}
		return nil
	})
}

// dropEcho forgets a wait whose answer was never written.
func (s *Session) dropEcho(id string) {
	s.mu.Lock()
	delete(s.echoWaits, id)
	s.mu.Unlock()
}

// ackEcho ends the wait for id: the CLI echoed the answer, or withdrew the
// request itself.
func (s *Session) ackEcho(id string) {
	s.mu.Lock()
	acked, ok := s.echoWaits[id]
	delete(s.echoWaits, id)
	s.mu.Unlock()
	if ok {
		close(acked)
	}
}

// withdrawControl records that the CLI cancelled request id: nothing may be
// written for it any more and no echo is due.
func (s *Session) withdrawControl(id string) {
	s.mu.Lock()
	if s.answeredControls == nil {
		s.answeredControls = map[string]bool{}
	}
	s.answeredControls[id] = true
	s.mu.Unlock()
	s.ackEcho(id)
}

func (s *Session) reportUnacknowledged(ctx context.Context, id string) {
	s.mu.Lock()
	delete(s.echoWaits, id)
	s.mu.Unlock()
	logger := s.logger
	if logger == nil {
		logger = slog.Default()
	}
	logger.WarnContext(ctx, "claude did not acknowledge a control answer",
		"session_id", s.sessionID,
		"request_id", vendor.SanitizeLabel(id),
		"waited", answerEchoTimeout.String(),
	)
	s.emitObservation(&Observation{Records: []transcript.Item{{
		ID:        "notice-unacknowledged-" + vendor.SanitizeLabel(id),
		SessionID: s.sessionID,
		TurnID:    s.normalizer.activeTurnID(),
		Kind:      transcript.Notice,
		RawRef:    "control-" + vendor.SanitizeLabel(id),
		Metadata:  transcript.NoticeMetadata{Level: "warning", Code: noticeCodeAnswerUnacknowledged},
		Content: transcript.NoticeContent{
			Text: "Claude has not acknowledged your answer to its request. If the session does not continue, stop it.",
		},
	}}})
}
