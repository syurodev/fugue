package claude

// Queue and background task controls (FUG-188, vendor-runtime §5.1): the
// adapter can withdraw a queued message, stop a background task, detach a
// blocking one, and interrupt the running turn while also cancelling
// everything still queued — the vendor's own semantics, relayed over the
// control channel. The plain Interrupt is untouched: its contract and its
// escalation order stay as shipped (vendor-runtime §5.1).

import (
	"context"
	"encoding/json"
	"strings"
	"unicode"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	controlCancelAsyncMessage = "cancel_async_message"
	controlStopTask           = "stop_task"
	controlBackgroundTasks    = "background_tasks"
	taskRequestIDPrefix       = "req-task-"
	maxControlIDLength        = 128
)

// InterruptReceipt reports what an interrupt with cancel_queued achieved: the
// queued message uuids the vendor cancelled and the ones it kept. The lists
// are the vendor's own bookkeeping ids, safe to surface.
type InterruptReceipt struct {
	Cancelled   []string
	StillQueued []string
}

type wireInterruptQueuedRequest struct {
	Subtype      string `json:"subtype"`
	CancelQueued bool   `json:"cancel_queued"`
}

type wireInterruptReceipt struct {
	Cancelled   []string `json:"cancelled"`
	StillQueued []string `json:"still_queued"`
}

type wireCancelAsyncRequest struct {
	Subtype string `json:"subtype"`
	UUID    string `json:"uuid"`
}

type wireCancelAsyncPayload struct {
	Cancelled bool `json:"cancelled"`
}

type wireTaskIDRequest struct {
	Subtype string `json:"subtype"`
	TaskID  string `json:"task_id"`
}

type wireToolUseIDRequest struct {
	Subtype   string `json:"subtype"`
	ToolUseID string `json:"tool_use_id"`
}

type wireBackgroundTaskPayload struct {
	Background bool `json:"background"`
}

// validateControlID refuses an empty, oversized or control-character id: the
// ids travel in protocol messages, and the vendor echoes them back.
func validateControlID(id, what string) error {
	if id == "" || len(id) > maxControlIDLength || strings.TrimSpace(id) == "" || IsDenylistedFlag(id) {
		return errcode.New(errcode.InvalidArgument, "claude: invalid "+what)
	}
	for _, r := range id {
		if unicode.IsControl(r) {
			return errcode.New(errcode.InvalidArgument, "claude: invalid "+what)
		}
	}
	return nil
}

// InterruptCancelQueued interrupts the running turn and asks the vendor to
// cancel every message still queued at the same time, returning its receipt.
// The turn's own end still arrives through the stream; a turn that outlives
// the interrupt budget fails typed without escalating to a stop — the
// receipt is advisory bookkeeping, unlike Interrupt's stop order.
func (s *Session) InterruptCancelQueued(ctx context.Context, turn vendor.TurnRef) (InterruptReceipt, error) {
	doneCh, err := s.validateInterruptTurn(turn)
	if err != nil {
		return InterruptReceipt{}, err
	}
	raw, err := json.Marshal(wireControlEnvelope{
		Type:      controlRequestFrame,
		RequestID: "req-interrupt-" + turn.ID,
		Request:   wireInterruptQueuedRequest{Subtype: controlInterrupt, CancelQueued: true},
	})
	if err != nil {
		return InterruptReceipt{}, errcode.Wrap(errcode.Internal, "encode interrupt request", err)
	}
	answer := s.registerControlWaiter("req-interrupt-" + turn.ID)
	if writeErr := s.writeControl(ctx, raw, controlRequestFrame); writeErr != nil {
		s.dropControlWaiter("req-interrupt-" + turn.ID)
		return InterruptReceipt{}, writeErr
	}
	got, err := s.awaitControlFor(ctx, answer, defaultInterruptTimeout, "queued interrupt")
	if err != nil {
		return InterruptReceipt{}, err
	}
	var receipt wireInterruptReceipt
	// An unreadable receipt is vendor data the adapter does not map; the
	// lists stay empty and the interrupt still took effect (VR-02).
	if json.Unmarshal(got.payload.raw, &receipt) != nil {
		receipt = wireInterruptReceipt{}
	}
	// Empty lists are the zero value: the vendor's empty array carries no
	// information beyond it.
	if len(receipt.Cancelled) == 0 {
		receipt.Cancelled = nil
	}
	if len(receipt.StillQueued) == 0 {
		receipt.StillQueued = nil
	}
	timer := s.clock.NewTimer(defaultInterruptTimeout)
	defer timer.Stop()
	select {
	case <-doneCh:
	case <-timer.C():
		return InterruptReceipt(receipt), errcode.New(errcode.DeadlineExceeded, "claude did not end the turn after the queued interrupt")
	case <-s.closeNotify:
		return InterruptReceipt(receipt), s.closedErr()
	case <-ctx.Done():
		return InterruptReceipt(receipt), errcode.Wrap(errcode.Canceled, "queued interrupt canceled", ctx.Err())
	}
	return InterruptReceipt(receipt), nil
}

// CancelAsyncMessage withdraws one queued message by its uuid before the
// vendor runs it; false means the vendor kept it (already running, unknown
// or finished).
func (s *Session) CancelAsyncMessage(ctx context.Context, msgUUID string) (bool, error) {
	if err := validateControlID(msgUUID, "message uuid"); err != nil {
		return false, err
	}
	got, err := s.requestControl(ctx, wireCancelAsyncRequest{
		Subtype: controlCancelAsyncMessage,
		UUID:    msgUUID,
	}, controlAnswerTimeout, "message cancellation request")
	if err != nil {
		return false, err
	}
	var payload wireCancelAsyncPayload
	if json.Unmarshal(got.payload.raw, &payload) != nil {
		payload = wireCancelAsyncPayload{} // unreadable vendor data maps to kept (VR-02)
	}
	return payload.Cancelled, nil
}

// StopTask asks the vendor to stop one background task by its id.
func (s *Session) StopTask(ctx context.Context, taskID string) error {
	if err := validateControlID(taskID, "task id"); err != nil {
		return err
	}
	_, err := s.requestControl(ctx, wireTaskIDRequest{
		Subtype: controlStopTask,
		TaskID:  taskID,
	}, controlAnswerTimeout, "task stop request")
	return err
}

// BackgroundTask asks the vendor to detach the blocking subagent or command
// started by a tool call; true means the vendor detached it and the turn
// continues without waiting for it.
func (s *Session) BackgroundTask(ctx context.Context, toolUseID string) (bool, error) {
	if err := validateControlID(toolUseID, "tool use id"); err != nil {
		return false, err
	}
	got, err := s.requestControl(ctx, wireToolUseIDRequest{
		Subtype:   controlBackgroundTasks,
		ToolUseID: toolUseID,
	}, controlAnswerTimeout, "background task request")
	if err != nil {
		return false, err
	}
	var payload wireBackgroundTaskPayload
	if json.Unmarshal(got.payload.raw, &payload) != nil {
		payload = wireBackgroundTaskPayload{} // unreadable vendor data maps to not detached (VR-02)
	}
	return payload.Background, nil
}
