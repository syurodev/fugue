package app

import (
	"context"
	"log/slog"
	"strconv"
	"time"

	"github.com/syurodev/fugue/internal/vendor"
)

// slowDeliveryLog is the time worth a log line: a delivery, or one step of a
// session actor.
const slowDeliveryLog = time.Second

// deliveryTimes splits the time of one delivery. The caller writes resume and
// wait, the actor writes the rest before it answers.
type deliveryTimes struct {
	resume, wait, snapshot, vendor, store time.Duration
	// delivered is true once the vendor took the message, whatever came after.
	delivered bool
}

type deliveryTimesKey struct{}

// logSlowDelivery records a slow Send, Steer, queued prompt or queue drain,
// split by where the time went. outcome is what the operation was after:
// "delivered" or "queued".
func logSlowDelivery(ctx context.Context, logger *slog.Logger, operation, sessionID string,
	total time.Duration, times *deliveryTimes, outcome string, done bool,
) {
	if total < slowDeliveryLog {
		return
	}
	logger.InfoContext(ctx, "a slow vendor input delivery finished", logFieldOperation, operation,
		logFieldSessionID, sessionID, "elapsed_ms", total.Milliseconds(),
		"resume_ms", times.resume.Milliseconds(), "actor_wait_ms", times.wait.Milliseconds(),
		"snapshot_ms", times.snapshot.Milliseconds(), "vendor_ms", times.vendor.Milliseconds(),
		"store_ms", times.store.Milliseconds(), outcome, done)
}

// stopwatch returns a function that gives the time since its last call, or
// since now, on the injected clock.
func (a *vendorSessionActor) stopwatch() func() time.Duration {
	last := a.manager.deps.Clock.Now()
	return func() time.Duration {
		now := a.manager.deps.Clock.Now()
		elapsed := now.Sub(last)
		last = now
		return elapsed
	}
}

// timeStep times one step of the actor, which serves nothing else meanwhile,
// and names a slow one in the log.
func (a *vendorSessionActor) timeStep(ctx context.Context, step string) func() {
	lap := a.stopwatch()
	return func() {
		if elapsed := lap(); elapsed >= slowDeliveryLog {
			a.manager.deps.Logger.InfoContext(context.WithoutCancel(ctx), "a slow vendor session step finished",
				"step", step, logFieldSessionID, a.info.ID, "elapsed_ms", elapsed.Milliseconds())
		}
	}
}

func commandName(kind commandKind) string {
	return map[commandKind]string{
		commandCreate: "create", commandReady: "ready", commandSend: "send", commandSteer: "steer",
		commandInterrupt: "interrupt", commandDetach: "detach", commandClose: "close", commandResume: "resume",
		commandActiveTurn: "active_turn", commandRecordEvent: "record_event", commandRecordItem: "record_item",
		commandSetMode: "set_mode", commandControl: "control", commandQueuePrompt: "queue_prompt",
	}[kind]
}

func controlName(op controlOpKind) string {
	return map[controlOpKind]string{
		controlOpSetModel: "set_model", controlOpContextUsage: "context_usage", controlOpMCPStatus: "mcp_status",
		controlOpMCPReconnect: "mcp_reconnect", controlOpMCPToggle: "mcp_toggle",
		controlOpMCPAuthenticate: "mcp_authenticate", controlOpMCPCallback: "mcp_callback",
		controlOpStopTask: "stop_task", controlOpBackgroundTask: "background_task",
		controlOpCancelQueued: "cancel_queued", controlOpSetEffort: "set_effort",
	}[op]
}

// stepName names a command for the step log; it carries no value of it.
func stepName(command *actorCommand) string {
	if command.kind == commandControl && command.control != nil {
		return controlName(command.control.op)
	}
	if name := commandName(command.kind); name != "" {
		return name
	}
	return "command_" + strconv.Itoa(int(command.kind))
}

// timesOf is where a command's delivery writes its times; a command nobody
// times gets a place of its own.
func timesOf(command *actorCommand) *deliveryTimes {
	if command.times != nil {
		return command.times
	}
	return &deliveryTimes{}
}

// observationStep names a frame of the vendor for the step log, by the field
// that makes the actor do the most with it.
func observationStep(observation *vendor.Observation, ok bool) string {
	switch {
	case !ok:
		return "process_exit"
	case observation.TurnEnd != nil:
		return "turn_end"
	case observation.ServerRequest != nil:
		return "server_request"
	case observation.Init != nil:
		return "init"
	case len(observation.Records) > 0 || len(observation.Updates) > 0:
		return "transcript"
	}
	return "observation"
}
