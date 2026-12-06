package claude

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendor"
)

// The permission mode of a Claude session (vendor-runtime §7). Fugue sets and
// switches it only through the vendor's own set_permission_mode control
// request: --permission-mode stays on the §8 denylist, because the CLI flag
// spells the default mode differently across versions while the control
// protocol does not. bypassPermissions is never listed and never sent.
const (
	controlSetPermissionMode = "set_permission_mode"
	modeRequestIDPrefix      = "req-mode-"
	modeSwitchTimeout        = 5 * time.Second
	// modeAliasManual is the name claude 2.1.332 shows for the default mode on
	// its command line and in some answers.
	modeAliasManual = "manual"
	modeDefault     = "default"
)

// permissionModes is the host allowlist, in the vendor's own protocol names.
func permissionModes() []string {
	return []string{modeDefault, "acceptEdits", "plan", "auto", "dontAsk"}
}

func modeCapability() vendor.ModeCapability {
	return vendor.ModeCapability{
		Modes: permissionModes(),
		Info: []vendor.ModeInfo{
			{ID: modeDefault, Label: "Default"},
			{ID: "acceptEdits", Label: "Accept edits"},
			{ID: "plan", Label: "Plan"},
			{ID: "auto", Label: "Auto", AutoApproves: true},
			{ID: "dontAsk", Label: "Don't ask"},
		},
		Switch: vendor.ModeSwitchImmediate,
	}
}

func validateMode(mode string) error {
	if err := vendor.ValidateMode(modeCapability(), mode); err != nil {
		return fmt.Errorf("claude permission mode: %w", err)
	}
	return nil
}

// normalizeMode maps the CLI's alias for the default mode onto its protocol name.
func normalizeMode(mode string) string {
	if mode == modeAliasManual {
		return modeDefault
	}
	return mode
}

type wireModeRequest struct {
	Type      string          `json:"type"`
	RequestID string          `json:"request_id"`
	Request   wireModeSubtype `json:"request"`
}

type wireModeSubtype struct {
	Subtype string `json:"subtype"`
	Mode    string `json:"mode"`
}

var (
	_ vendor.ModeSwitcher = (*Session)(nil)
	_ vendor.ModeReporter = (*Session)(nil)
)

// PermissionMode returns the mode the vendor last reported as in effect.
func (s *Session) PermissionMode() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.mode
}

func (s *Session) setMode(mode string) {
	if mode == "" {
		return
	}
	s.mu.Lock()
	s.mode = normalizeMode(mode)
	s.mu.Unlock()
}

// routeControlResponse hands an answer to the waiter of its request id,
// together with the payload the normalizer decoded from it (FUG-187).
func (s *Session) routeControlResponse(obs *Observation) {
	payload := s.normalizer.takeControlData(obs.ControlResponse.RequestID)
	s.mu.Lock()
	ch := s.controlWaiters[obs.ControlResponse.RequestID]
	s.mu.Unlock()
	if ch == nil {
		return
	}
	select {
	case ch <- controlAnswer{resp: obs.ControlResponse, mode: obs.PermissionMode, payload: payload}:
	default:
	}
}

// controlAnswer is one control_response with the mode it reports and the
// payload the normalizer decoded from it (model echo, context usage).
type controlAnswer struct {
	resp    *ControlResponse
	mode    string
	payload controlPayload
}

func (s *Session) registerControlWaiter(id string) chan controlAnswer {
	ch := make(chan controlAnswer, 1)
	s.mu.Lock()
	s.controlWaiters[id] = ch
	s.mu.Unlock()
	return ch
}

func (s *Session) dropControlWaiter(id string) {
	s.mu.Lock()
	delete(s.controlWaiters, id)
	s.mu.Unlock()
}

// SetPermissionMode asks the vendor to switch the running session to mode and
// returns the mode the vendor reports. The mode counts only on the vendor's
// success answer; a refusal leaves the previous mode, and the vendor's error
// text never leaves the adapter.
func (s *Session) SetPermissionMode(ctx context.Context, mode string) (vendor.ModeResult, error) {
	if mode == "" {
		return vendor.ModeResult{}, vendor.ErrInvalidMode
	}
	if err := validateMode(mode); err != nil {
		return vendor.ModeResult{}, err
	}
	s.mu.Lock()
	closed := s.state == stateClosed
	s.mu.Unlock()
	if closed {
		return vendor.ModeResult{}, s.closedErr()
	}
	suffix, err := s.idGen.NewID()
	if err != nil {
		return vendor.ModeResult{}, errcode.Wrap(errcode.Internal, "generate mode request id", err)
	}
	id := modeRequestIDPrefix + suffix
	raw, err := json.Marshal(wireModeRequest{
		Type: controlRequestFrame, RequestID: id,
		Request: wireModeSubtype{Subtype: controlSetPermissionMode, Mode: mode},
	})
	if err != nil {
		return vendor.ModeResult{}, errcode.Wrap(errcode.Internal, "encode permission mode request", err)
	}
	answer := s.registerControlWaiter(id)
	defer s.dropControlWaiter(id)
	if err := s.writeControl(ctx, raw, controlRequestFrame); err != nil {
		return vendor.ModeResult{}, err
	}
	return s.awaitModeAnswer(ctx, answer, mode)
}

// awaitModeAnswer waits for the vendor's answer to a switch request.
func (s *Session) awaitModeAnswer(ctx context.Context, answer <-chan controlAnswer, asked string) (vendor.ModeResult, error) {
	timer := s.clock.NewTimer(modeSwitchTimeout)
	defer timer.Stop()
	select {
	case got := <-answer:
		if got.resp.Subtype != controlResponseSuccess {
			return vendor.ModeResult{}, errcode.New(errcode.FailedPrecondition, "claude refused the permission mode change")
		}
		applied := got.mode
		if applied == "" {
			applied = asked
		}
		s.setMode(applied)
		return vendor.ModeResult{Mode: applied, Applied: true}, nil
	case <-timer.C():
		return vendor.ModeResult{}, errcode.New(errcode.DeadlineExceeded, "claude did not answer the permission mode change")
	case <-s.closeNotify:
		return vendor.ModeResult{}, s.closedErr()
	case <-ctx.Done():
		return vendor.ModeResult{}, errcode.Wrap(errcode.Canceled, "permission mode change canceled", ctx.Err())
	}
}

// writeControl writes one control frame line under the write lock; the frame
// type names the direction in the protocol log, which carries counts only,
// never content (§12).
func (s *Session) writeControl(ctx context.Context, raw []byte, frameType string) error {
	select {
	case s.writeSem <- struct{}{}:
		defer func() { <-s.writeSem }()
	case <-s.closeNotify:
		return s.closedErr()
	case <-ctx.Done():
		return errcode.Wrap(errcode.Canceled, "control request canceled", ctx.Err())
	}
	if err := s.proc.WriteLine(raw); err != nil {
		if errors.Is(err, process.ErrStdinClosed) {
			return vendor.ErrSessionClosed
		}
		return errcode.Wrap(errcode.Internal, "write control request", err)
	}
	vendor.LogProtocolFrame(ctx, s.logger, s.sessionID, "stdin", frameType, len(raw))
	return nil
}

// requireNative refuses attachments this vendor cannot take natively.
func requireNative(atts []vendor.Attachment) error {
	capab := Capability()
	if err := vendor.RequireNative(atts, &capab); err != nil {
		return fmt.Errorf("check attachments: %w", err)
	}
	return nil
}
