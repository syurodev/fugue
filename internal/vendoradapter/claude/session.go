package claude

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"log/slog"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	roleUser                = "user"
	contentTypeText         = "text"
	contentTypeThinking     = "thinking"
	controlRequestFrame     = "control_request"
	controlInterrupt        = "interrupt"
	controlInitialize       = "initialize"
	controlResponseSuccess  = "success"
	noticeLevelInfo         = "info"
	noticeCodeUnsupported   = "unsupported_event"
	systemSubtypeStatus     = "status"
	defaultInterruptTimeout = 10 * time.Second
	observationBufferSize   = 256
)

// controlInitializeRequestIDPrefix names the spawn-time initialize request; the
// reader routes its control_response to the handshake by the minted id.
const controlInitializeRequestIDPrefix = "req-init-"

type sessionState int

const (
	stateStarting sessionState = iota
	stateReady
	stateRunning
	stateClosed
)

// Session runs one supervised Claude Code CLI process.
type Session struct {
	// effort is the level in effect as Fugue set it, empty for the default;
	// guarded by mu.
	effort string

	sessionID    string
	logger       *slog.Logger
	proc         *process.Process
	normalizer   *Normalizer
	clock        clock.Clock
	idGen        ids.Generator
	obsCh        chan Observation
	closeNotify  chan struct{}
	readerDoneCh chan struct{}
	// initRequestID is the request id of the initialize control request written
	// at spawn; the reader routes the matching control_response to the
	// handshake (vendor-runtime §5.1). Immutable after construction.
	initRequestID string

	writeSem    chan struct{}
	mu          sync.Mutex
	state       sessionState
	currentTurn string
	turnDoneCh  chan struct{}
	fatalErr    error
	// mode is the permission mode the vendor last reported as in effect;
	// controlWaiters holds the callers waiting for a control answer by request
	// id, and answeredControls the inbound requests Resolve already answered
	// so a replayed answer fails typed instead of writing twice (FUG-188).
	mode             string
	controlWaiters   map[string]chan controlAnswer
	answeredControls map[string]bool
	// echoWaits holds, per answered inbound request id, the channel closed
	// when the CLI echoes the answer or withdraws the request (FUG-260).
	echoWaits map[string]chan struct{}

	// obsMu orders emitObservation against closing obsCh; titles is the
	// session-title state (FUG-215).
	obsMu     sync.RWMutex
	obsClosed bool
	titles    *sessionTitler

	closeOnce  sync.Once
	closeProof process.StopProof
	closeErr   error
}

var _ vendor.Session = (*Session)(nil)

type wireUserContent struct {
	Type   string          `json:"type"`
	Text   string          `json:"text,omitempty"`
	Source *wireUserSource `json:"source,omitempty"`
}

// wireUserSource is the base64 payload of an image or document block.
type wireUserSource struct {
	Type      string `json:"type"`
	MediaType string `json:"media_type"`
	Data      string `json:"data"`
}

type wireUserMessagePayload struct {
	Role    string            `json:"role"`
	Content []wireUserContent `json:"content"`
}

type wireUserMessage struct {
	Type    string                 `json:"type"`
	UUID    string                 `json:"uuid,omitempty"`
	Message wireUserMessagePayload `json:"message"`
}

type wireControlSubtype struct {
	Subtype string `json:"subtype"`
}

type wireControlRequest struct {
	Type      string             `json:"type"`
	RequestID string             `json:"request_id"`
	Request   wireControlSubtype `json:"request"`
}

// Observations returns the bounded channel of normalized stream observations.
// The channel is closed when the session terminates.
func (s *Session) Observations() <-chan Observation {
	return s.obsCh
}

// SlashCommands returns the normalizer's latest vendor-order command list.
func (s *Session) SlashCommands() []vendor.SlashCommand { return s.normalizer.SlashCommands() }

// PID returns the operating system process ID of the supervised CLI.
func (s *Session) PID() int {
	return s.proc.PID()
}

// Identity returns the persistent process identity for crash recovery.
func (s *Session) Identity() process.Identity {
	return s.proc.Identity()
}

// OwnsPID reports whether pid belongs to this session's process tree; an
// unreadable tree is an error and the caller fails closed (Q-41 A).
func (s *Session) OwnsPID(pid int) (bool, error) {
	owned, err := s.proc.OwnsPID(pid)
	if err != nil {
		return false, errcode.Wrap(errcode.Internal, "read the session process tree", err)
	}
	return owned, nil
}

// TreeEmpty reports whether this session's process containment is verified to
// have no remaining live processes.
func (s *Session) TreeEmpty() (bool, error) {
	empty, err := s.proc.TreeEmpty()
	if err != nil {
		return false, errcode.Wrap(errcode.Internal, "check whether the session process tree is empty", err)
	}
	return empty, nil
}

// ExitStatus reports how the session process ended (vendor.ExitReporter).
func (s *Session) ExitStatus() vendor.ExitStatus {
	return vendor.ProcessExitStatus(s.proc)
}

// StderrRing returns the 64 KiB ring buffer capturing raw process stderr.
func (s *Session) StderrRing() *process.RingBuffer {
	return s.proc.StderrRing()
}

// userContent builds the message's content blocks: the text, then each image
// as an image block and each PDF as a document block, all base64.
func userContent(text string, atts []vendor.Attachment) []wireUserContent {
	content := make([]wireUserContent, 0, 1+len(atts))
	if text != "" {
		content = append(content, wireUserContent{Type: contentTypeText, Text: text})
	}
	for i := range atts {
		blockType := "image"
		if atts[i].Kind() == vendor.AttachmentPDF {
			blockType = "document"
		}
		content = append(content, wireUserContent{Type: blockType, Source: &wireUserSource{
			Type: "base64", MediaType: atts[i].MediaType, Data: base64.StdEncoding.EncodeToString(atts[i].Data),
		}})
	}
	return content
}

func encodeUserMessage(msgUUID, text string, atts []vendor.Attachment) ([]byte, error) {
	msg := wireUserMessage{
		Type: roleUser,
		UUID: msgUUID,
		Message: wireUserMessagePayload{
			Role:    roleUser,
			Content: userContent(text, atts),
		},
	}
	raw, err := json.Marshal(msg)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode user message", err)
	}
	return raw, nil
}

// Send delivers one user message or slash command to the vendor process on
// stdin and returns the new TurnRef. It validates the input and returns
// vendor.ErrBusy if a turn is already in progress.
func (s *Session) Send(ctx context.Context, in vendor.Input) (vendor.TurnRef, error) {
	if err := vendor.ValidateInput(in); err != nil {
		return vendor.TurnRef{}, errcode.Wrap(errcode.InvalidArgument, "validate input", err)
	}
	if err := requireNative(in.Attachments); err != nil {
		return vendor.TurnRef{}, errcode.Wrap(errcode.CodeOf(err), "check attachments", err)
	}

	turnID, err := s.idGen.NewID()
	if err != nil {
		return vendor.TurnRef{}, errcode.Wrap(errcode.Internal, "generate turn id", err)
	}
	msgUUID, err := s.idGen.NewID()
	if err != nil {
		return vendor.TurnRef{}, errcode.Wrap(errcode.Internal, "generate message uuid", err)
	}

	raw, err := encodeUserMessage(msgUUID, in.Text, in.Attachments)
	if err != nil {
		return vendor.TurnRef{}, err
	}

	select {
	case s.writeSem <- struct{}{}:
		defer func() { <-s.writeSem }()
	case <-ctx.Done():
		return vendor.TurnRef{}, errcode.Wrap(errcode.Canceled, "send canceled", ctx.Err())
	}

	s.mu.Lock()
	if s.state == stateClosed {
		s.mu.Unlock()
		return vendor.TurnRef{}, s.closedErr()
	}
	if s.state != stateReady {
		s.mu.Unlock()
		return vendor.TurnRef{}, vendor.ErrBusy
	}

	s.state = stateRunning
	s.currentTurn = turnID
	s.turnDoneCh = make(chan struct{})
	s.normalizer.BeginTurn(turnID)
	s.normalizer.RegisterSend(turnID, msgUUID)
	s.mu.Unlock()

	if err := s.proc.WriteLine(raw); err != nil {
		s.normalizer.UnregisterSend(msgUUID)
		s.rollbackTurn()
		if errors.Is(err, process.ErrStdinClosed) {
			return vendor.TurnRef{}, vendor.ErrSessionClosed
		}
		return vendor.TurnRef{}, errcode.Wrap(errcode.Internal, "write user message", err)
	}
	vendor.LogProtocolFrame(ctx, s.logger, s.sessionID, "stdin", roleUser, len(raw))
	s.titles.promptSent(ctx, in.Text)

	return vendor.TurnRef{ID: turnID}, nil
}

// Steer sends a user message while a turn is actively running, without
// allocating a new turn ID.
func (s *Session) Steer(ctx context.Context, turn vendor.TurnRef, in vendor.Input) error {
	if err := vendor.ValidateInput(in); err != nil {
		return errcode.Wrap(errcode.InvalidArgument, "validate steer input", err)
	}
	if err := requireNative(in.Attachments); err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "check attachments", err)
	}

	steerUUID, err := s.idGen.NewID()
	if err != nil {
		return errcode.Wrap(errcode.Internal, "generate steer uuid", err)
	}

	msg := wireUserMessage{
		Type: roleUser,
		UUID: steerUUID,
		Message: wireUserMessagePayload{
			Role:    roleUser,
			Content: userContent(in.Text, in.Attachments),
		},
	}
	raw, err := json.Marshal(msg)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "encode steer message", err)
	}

	select {
	case s.writeSem <- struct{}{}:
		defer func() { <-s.writeSem }()
	case <-ctx.Done():
		return errcode.Wrap(errcode.Canceled, "steer canceled", ctx.Err())
	}

	s.mu.Lock()
	if s.state == stateClosed {
		s.mu.Unlock()
		return s.closedErr()
	}
	if s.state != stateRunning || s.currentTurn != turn.ID {
		s.mu.Unlock()
		return vendor.ErrTurnNotRunning
	}
	s.normalizer.RegisterSteer(turn.ID, steerUUID)
	s.mu.Unlock()

	if err := s.proc.WriteLine(raw); err != nil {
		s.normalizer.UnregisterSteer(steerUUID)
		if errors.Is(err, process.ErrStdinClosed) {
			return vendor.ErrSessionClosed
		}
		return errcode.Wrap(errcode.Internal, "write steer message", err)
	}
	vendor.LogProtocolFrame(ctx, s.logger, s.sessionID, "stdin", roleUser, len(raw))
	return nil
}

func (s *Session) escalateInterrupt(ctx context.Context, msg string) error {
	slog.WarnContext(ctx, msg, "session_id", s.sessionID)
	if _, closeErr := s.Close(context.WithoutCancel(ctx), vendor.CloseHostStop); closeErr != nil {
		slog.WarnContext(ctx, "claude interrupt: close failed after timeout", "session_id", s.sessionID, "error", closeErr)
	}
	return errcode.New(errcode.DeadlineExceeded, "turn interrupt timed out; session stopped")
}

func (s *Session) acquireInterruptWrite(ctx context.Context, timer clock.Timer) error {
	select {
	case s.writeSem <- struct{}{}:
		return nil
	default:
	}
	select {
	case s.writeSem <- struct{}{}:
		return nil
	case <-timer.C():
		return s.escalateInterrupt(ctx, "claude interrupt: write acquisition timed out, escalating to stop")
	case <-ctx.Done():
		return errcode.Wrap(errcode.Canceled, "turn interrupt canceled", ctx.Err())
	}
}

func (s *Session) validateInterruptTurn(turn vendor.TurnRef) (chan struct{}, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.state == stateClosed {
		return nil, s.closedErr()
	}
	if s.state != stateRunning || s.currentTurn != turn.ID {
		return nil, vendor.ErrTurnNotRunning
	}
	return s.turnDoneCh, nil
}

func (s *Session) awaitInterruptDone(ctx context.Context, doneCh <-chan struct{}, timer clock.Timer) error {
	select {
	case <-doneCh:
		return nil
	case <-timer.C():
		return s.escalateInterrupt(ctx, "claude interrupt: turn did not finish within 10s, escalating to stop")
	case <-ctx.Done():
		return errcode.Wrap(errcode.Canceled, "turn interrupt canceled", ctx.Err())
	}
}

// Interrupt transmits a protocol control message interrupt on stdin and
// awaits turn conclusion up to 10 s. If the turn does not finish within 10 s,
// it escalates to the stop order and closes the session.
func (s *Session) Interrupt(ctx context.Context, turn vendor.TurnRef) error {
	ctrl := wireControlRequest{
		Type:      controlRequestFrame,
		RequestID: "req-interrupt-" + turn.ID,
		Request: wireControlSubtype{
			Subtype: controlInterrupt,
		},
	}
	raw, err := json.Marshal(ctrl)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "encode interrupt request", err)
	}

	if _, valErr := s.validateInterruptTurn(turn); valErr != nil {
		return valErr
	}

	timer := s.clock.NewTimer(defaultInterruptTimeout)
	defer timer.Stop()

	if acqErr := s.acquireInterruptWrite(ctx, timer); acqErr != nil {
		return acqErr
	}

	doneCh, err := s.validateInterruptTurn(turn)
	if err != nil {
		<-s.writeSem
		return err
	}

	writeErr := s.proc.WriteLine(raw)
	<-s.writeSem
	if writeErr == nil {
		logFrame(ctx, s, "stdin", controlRequestFrame, raw)
	}

	if writeErr != nil {
		slog.ErrorContext(ctx, "claude interrupt: write control message failed, closing session", "session_id", s.sessionID, "error", writeErr)
		if _, closeErr := s.Close(context.WithoutCancel(ctx), vendor.CloseHostStop); closeErr != nil {
			slog.WarnContext(ctx, "claude interrupt: close failed after write error", "session_id", s.sessionID, "error", closeErr)
		}
		return errcode.Wrap(errcode.Internal, "write interrupt control message", writeErr)
	}

	return s.awaitInterruptDone(ctx, doneCh, timer)
}

// Close idempotently closes stdin, executes the stop escalation order, and
// returns the resulting StopProof.
func (s *Session) Close(ctx context.Context, reason vendor.CloseReason) (process.StopProof, error) {
	s.closeOnce.Do(func() {
		s.mu.Lock()
		s.state = stateClosed
		if s.turnDoneCh != nil {
			close(s.turnDoneCh)
			s.turnDoneCh = nil
		}
		s.mu.Unlock()
		s.normalizer.clearInboundSuggestions()

		close(s.closeNotify)
		if err := s.proc.CloseStdin(); err != nil {
			slog.WarnContext(ctx, "claude close: close stdin error", "session_id", s.sessionID, "error", err)
		}
		proof, err := s.proc.Stop(ctx)
		if err != nil {
			slog.WarnContext(ctx, "claude close: stop process error", "session_id", s.sessionID, "error", err)
		}
		s.closeProof = proof
		s.closeErr = err

		<-s.readerDoneCh
		s.titles.close()
	})
	return s.closeProof, s.closeErr
}

func (s *Session) rollbackTurn() {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.state == stateRunning {
		s.state = stateReady
		s.currentTurn = ""
		if s.turnDoneCh != nil {
			close(s.turnDoneCh)
			s.turnDoneCh = nil
		}
		s.normalizer.RollbackTurn()
	}
}

func (s *Session) closedErr() error {
	if s.fatalErr != nil {
		return s.fatalErr
	}
	return vendor.ErrSessionClosed
}
