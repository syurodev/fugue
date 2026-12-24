package app

import (
	"context"
	"errors"
	"fmt"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

type commandKind uint8

const (
	commandCreate commandKind = iota
	commandReady
	commandSend
	commandSteer
	commandInterrupt
	commandDetach
	commandClose
	commandResume
	commandActiveTurn
	commandRecordEvent
	commandRecordItem
	commandSetMode
	commandControl
	commandQueuePrompt
)

type transcriptItemOp struct {
	prev *transcript.Item
	next *transcript.Item
}

type actorCommand struct {
	kind    commandKind
	input   vendor.Input
	reason  vendor.CloseReason
	turnOut *string
	event   *vendorstore.Event
	itemOp  *transcriptItemOp
	mode    string
	modeOut *vendor.ModeResult
	control *actorControl
	queued  *queuedPrompt
	// times takes the split of a delivery's time; nil outside one.
	times *deliveryTimes
}

type actorRequest struct {
	command actorCommand
	result  chan error
}

type vendorSessionActor struct {
	manager       *VendorSessions
	info          vendorstore.Session
	session       vendor.Session
	traceTap      process.FrameTap
	obs           <-chan vendor.Observation
	commands      chan actorRequest
	state         vendor.State
	sequence      int64
	turnID        string
	slashCommands []vendor.SlashCommand
	// title is the title last written for the session and pendingTitle one the
	// vendor reported that waits for an unlocked vault; both are plaintext in
	// memory only, the store keeps the title sealed.
	title, pendingTitle string
	turns               map[string]bool
	// closedVendorTurns remembers vendor-origin turns that ended normally so a
	// late item (a background subagent's output) is stored under the closed
	// turn row instead of reopening it, which the store rejects as a duplicate.
	closedVendorTurns map[string]bool
	turnStartedAt     map[string]time.Time
	turnItemCount     map[string]int
	// cwd is the session's working directory and snaps the opening snapshot of
	// each open turn (git-guard §3.1); a zero TurnSnapshot marks a failed one.
	cwd   string
	snaps map[string]TurnSnapshot
	// warm closes when the background warm-up of the shadow index has ended.
	warm       chan struct{}
	warmTask   *supervise.Task
	finished   bool
	stopProved bool
	// attached turns on once the create or resume command has committed:
	// a real process reports observations immediately, and none may be
	// appended before the session row exists.
	attached             bool
	task                 *supervise.Task
	vaultSub             *vault.Subscription
	done                 chan struct{}
	interruptResults     chan vaultInterruptResult
	vaultInterruptTurnID string
	userInterruptTurnID  string
	closeResults         chan actorCloseResult
	detachResults        chan actorCloseResult
	touchCh              chan struct{}
	idleTimer            clock.Timer
	idleCh               <-chan time.Time
	detaching            bool
	activity             vendor.Activity
	closeOnce            sync.Once
	closeMu              sync.Mutex
	closeReason          vendor.CloseReason
}

func newVendorSessionActor(manager *VendorSessions, info *vendorstore.Session, session vendor.Session, obs <-chan vendor.Observation) *vendorSessionActor {
	_, vaultSub := manager.deps.Vault.Observe()
	state := vendor.State{Kind: vendor.SessionState(info.State), Reason: vendor.WaitingReason(info.WaitingReason)}
	sequence := info.LastSequence
	if sequence == 0 {
		sequence = 1
	}
	return &vendorSessionActor{
		manager: manager, info: *info, session: session, obs: obs,
		commands: make(chan actorRequest), state: state,
		sequence: sequence, turns: make(map[string]bool), closedVendorTurns: make(map[string]bool),
		turnStartedAt: make(map[string]time.Time), turnItemCount: make(map[string]int),
		snaps: make(map[string]TurnSnapshot), vaultSub: vaultSub, done: make(chan struct{}),
		interruptResults: make(chan vaultInterruptResult, 1), closeResults: make(chan actorCloseResult, 1),
		detachResults: make(chan actorCloseResult, 1), touchCh: make(chan struct{}, 1),
	}
}

func (a *vendorSessionActor) run(ctx context.Context) error {
	defer close(a.done)
	defer a.manager.resolveTurnWaiter(a.info.ID, errcode.New(errcode.Unavailable, "vendor session ended"))
	defer a.manager.removeActor(a.info.ID, a)
	defer a.manager.activity.Forget(a.info.ID)
	defer a.dropQueue("the session ended")
	if ended := a.manager.deps.OnSessionEnded; ended != nil {
		defer ended(a.info.ID)
	}
	defer a.vaultSub.Close()
	defer a.releaseSessionSnapshots(ctx)
	defer a.stopWarmUp()
	defer a.retirePeerOwner()
	defer a.stopIdleTimer()
	defer a.closeTrace()
	for {
		if err := a.runStep(ctx); err != nil {
			return err
		}
		if a.finished {
			return nil
		}
	}
}

func (a *vendorSessionActor) runStep(ctx context.Context) error {
	var observations <-chan vendor.Observation
	var vaultEvents <-chan vault.Snapshot
	if a.attached {
		observations, vaultEvents = a.obs, a.vaultSub.Events()
	}
	select {
	case req := <-a.commands:
		defer a.timeStep(ctx, stepName(&req.command))()
		return a.handleRequest(ctx, &req)
	case observation, ok := <-observations:
		defer a.timeStep(ctx, observationStep(&observation, ok))()
		return a.failOnError(ctx, a.handleObserved(ctx, &observation, ok))
	case snapshot, ok := <-vaultEvents:
		defer a.timeStep(ctx, "vault")()
		return a.handleVaultEvent(ctx, snapshot, ok)
	case result := <-a.interruptResults:
		defer a.timeStep(ctx, "interrupt_result")()
		return a.failOnError(ctx, a.handleInterruptResult(ctx, result))
	case result := <-a.detachResults:
		defer a.timeStep(ctx, "detach_result")()
		a.noteStop(ctx, result.proof, result.err)
		return a.failOnError(ctx, a.persistDetach(ctx, result.proof, result.err))
	case result := <-a.closeResults:
		defer a.timeStep(ctx, "close_result")()
		a.noteStop(ctx, result.proof, result.err)
		return a.failOnError(ctx, a.persistClose(ctx, result.reason, result.proof, result.err))
	case <-a.touchCh:
		a.resetIdleTimer(ctx)
	case <-a.idleCh:
		a.handleIdleTimeout(ctx)
	case <-ctx.Done():
		return a.stopAfterHostCancel(ctx)
	}
	return nil
}

func (a *vendorSessionActor) failOnError(ctx context.Context, err error) error {
	if err != nil {
		return a.fail(ctx, err)
	}
	return nil
}

func (a *vendorSessionActor) handleRequest(ctx context.Context, req *actorRequest) error {
	err := a.handleCommand(ctx, &req.command)
	req.result <- err
	if a.finished {
		return nil
	}
	if errors.Is(err, ErrVendorActorFailed) {
		return a.fail(ctx, err)
	}
	return nil
}

func (a *vendorSessionActor) handleObserved(ctx context.Context, observation *vendor.Observation, ok bool) error {
	if !ok {
		return a.processExited(ctx)
	}
	return a.handleObservation(ctx, observation)
}

func (a *vendorSessionActor) handleVaultEvent(ctx context.Context, snapshot vault.Snapshot, ok bool) error {
	if !ok {
		snapshot = a.manager.deps.Vault.Snapshot()
	} else if a.vaultSub.Lagging() {
		snapshot = a.vaultSub.Resync()
	}
	if err := a.handleVaultState(ctx, snapshot); err != nil {
		return err
	}
	return nil
}

func (a *vendorSessionActor) stopAfterHostCancel(ctx context.Context) error {
	proof, err := a.session.Close(context.WithoutCancel(ctx), vendor.CloseHostStop)
	a.noteStop(ctx, proof, err)
	if err != nil {
		a.manager.deps.Logger.ErrorContext(context.WithoutCancel(ctx), "stopping vendor session actor after host cancellation failed", "proof", proof.Status)
	}
	a.finished = true
	return nil
}

func (a *vendorSessionActor) recordStopResult(proof process.StopProof, err error) {
	a.stopProved = err == nil && proof.Status == process.StopProofProved
}

func (a *vendorSessionActor) retirePeerOwner() {
	if a.stopProved {
		return
	}
	owner, ok := a.session.(vendor.PeerOwner)
	if !ok {
		owner = missingPeerOwner{}
	}
	a.manager.retainOwner(owner)
}

func (a *vendorSessionActor) handleCommand(ctx context.Context, command *actorCommand) error {
	switch command.kind {
	case commandReady:
		return a.markReady(ctx)
	case commandCreate:
		return a.createSession(ctx)
	case commandResume:
		return a.resumeSession(ctx)
	case commandSend:
		return a.syncAfter(ctx, a.send(ctx, command.input, timesOf(command)))
	case commandSetMode:
		return a.setPermissionMode(ctx, command.mode, command.modeOut)
	case commandSteer:
		return a.steer(ctx, command.input, timesOf(command))
	case commandInterrupt:
		return a.interrupt(ctx)
	case commandDetach:
		return a.startDetach()
	case commandClose:
		return a.requestClose(command.reason)
	case commandActiveTurn, commandRecordEvent, commandRecordItem, commandControl, commandQueuePrompt:
		return a.handleRecordCommand(ctx, command)
	default:
		return errcode.New(errcode.InvalidArgument, "unknown vendor session command")
	}
}

func (a *vendorSessionActor) handleRecordCommand(ctx context.Context, command *actorCommand) error {
	if command.kind == commandControl {
		return a.handleControl(ctx, command.control)
	}
	if command.kind == commandActiveTurn {
		return a.readActiveTurn(command.turnOut)
	}
	if command.kind == commandQueuePrompt {
		return a.queuePrompt(command.queued)
	}
	if command.kind == commandRecordEvent {
		return a.append(ctx, command.event)
	}
	if command.itemOp.prev != nil {
		return a.updateItem(ctx, command.itemOp.prev, command.itemOp.next)
	}
	return a.recordItem(ctx, command.itemOp.next)
}

func (a *vendorSessionActor) markReady(ctx context.Context) error {
	if err := a.transition(ctx, vendor.Fact{Kind: vendor.FactReady}); err != nil {
		return err
	}
	a.resetIdleTimer(ctx)
	return nil
}

func (a *vendorSessionActor) readActiveTurn(out *string) error {
	turnID := a.activeTurnID()
	if turnID == "" {
		return errcode.New(errcode.FailedPrecondition, "no active vendor turn")
	}
	*out = turnID
	return nil
}

func (a *vendorSessionActor) activeTurnID() string {
	if a.turnID != "" {
		return a.turnID
	}
	if len(a.turns) != 1 {
		return ""
	}
	for id := range a.turns {
		return id
	}
	return ""
}

func (a *vendorSessionActor) createSession(ctx context.Context) error {
	if err := a.manager.deps.Store.CreateSession(context.WithoutCancel(ctx), &a.info); err != nil {
		return actorWriteFailure(opCreateSession, "", err)
	}
	if err := a.manager.deps.Transcripts.RegisterSession(a.info.ID); err != nil {
		return actorWriteFailure(opRegisterSession, "", err)
	}
	a.attached = true
	a.startWarmUp()
	a.logSessionStart(ctx, "fresh")
	return nil
}

func (a *vendorSessionActor) resumeSession(ctx context.Context) error {
	next, _, err := vendor.Transition(a.state, vendor.Fact{Kind: vendor.FactResume})
	if err != nil {
		return fmt.Errorf("resume vendor session state: %w", err)
	}
	if err := a.manager.deps.Transcripts.RegisterSession(a.info.ID); err != nil {
		return fmt.Errorf("register resumed transcript topics: %w", err)
	}
	if err := a.append(ctx, &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, State: vendorstore.StateStarting,
		ProcessPID: a.info.ProcessPID, ProcessStartToken: a.info.ProcessStartToken,
		ProcessScopeUnit: a.info.ProcessScopeUnit, PermissionMode: a.info.PermissionMode, Effort: &a.info.Effort,
	}); err != nil {
		return err
	}
	// Before any frame of the new process is read: only the old one's runs are
	// stored as not ended here.
	if err := a.settle(ctx); err != nil {
		return err
	}
	a.state, a.attached = next, true
	a.startWarmUp()
	a.logSessionStart(ctx, "resume")
	return nil
}

// handToVendor takes the start snapshot and gives the input to the vendor.
func (a *vendorSessionActor) handToVendor(ctx context.Context, input vendor.Input, times *deliveryTimes,
	lap func() time.Duration,
) (TurnSnapshot, vendor.TurnRef, error) {
	start := a.beginTurnSnapshot(ctx)
	times.snapshot = lap()
	// The vault may have locked while the snapshot ran.
	if err := a.requireVault(); err != nil {
		return start, vendor.TurnRef{}, err
	}
	var turn vendor.TurnRef
	var err error
	silent := a.handOver(ctx, func() bool {
		turn, err = a.session.Send(ctx, input)
		return err != nil
	})
	times.vendor, times.delivered = lap(), err == nil
	if silent != nil {
		return start, turn, silent
	}
	if err != nil {
		a.logError(ctx, "vendor turn send failed", err)
		if errors.Is(err, vendor.ErrSessionClosed) {
			return start, turn, vendor.ErrSessionClosed
		}
		return start, turn, safeActorError(err)
	}
	return start, turn, nil
}

// send starts a turn. times takes where the time went.
func (a *vendorSessionActor) send(ctx context.Context, input vendor.Input, times *deliveryTimes) error {
	if a.detaching {
		return vendor.ErrSessionClosed
	}
	if a.state.Kind != vendor.StateReady {
		return vendor.ErrBusy
	}
	// The opening snapshot precedes the input, so the diff holds only what the
	// turn changed.
	lap := a.stopwatch()
	start, turn, err := a.handToVendor(ctx, input, times, lap)
	if err != nil {
		a.dropTurnSnapshot(ctx, start)
		return err
	}
	defer func() { times.store = lap() }()
	next, _, err := vendor.Transition(a.state, vendor.Fact{Kind: vendor.FactFugueSend})
	if err != nil {
		return fmt.Errorf("start Fugue turn state: %w", err)
	}
	state, waiting := stateToStore(next)
	if appendErr := a.append(ctx, &vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: turn.ID, TurnOrigin: vendorstore.TurnOriginFugue, State: state, WaitingReason: waiting}); appendErr != nil {
		if closeErr := a.requestClose(vendor.CloseActorFailure); closeErr != nil {
			return closeErr
		}
		return errcode.New(errcode.Unavailable, "vendor turn could not be persisted; session is closing")
	}
	a.stopIdleTimer()
	a.turnID, a.turns[turn.ID] = turn.ID, true
	a.trackTurnSnapshot(turn.ID, start)
	a.state = next
	a.logTurnStart(ctx, turn.ID)
	a.manager.notifyTurnStarted(a.info.ID)
	itemID, err := a.manager.deps.IDs.NewID()
	if err != nil {
		return errcode.New(errcode.Internal, "could not allocate transcript item identity")
	}
	origin := string(input.Origin)
	if origin == "" {
		origin = string(vendor.OriginUser)
	}
	item := transcript.Item{
		ID: itemID, SessionID: a.info.ID, TurnID: turn.ID, Kind: transcript.UserMessage,
		Metadata: transcript.UserMessageMetadata{Origin: origin},
		Content:  transcript.UserMessageContent{Text: input.Text},
	}
	if err := a.recordItem(ctx, &item); err != nil {
		return err
	}
	config.TriggerCrashPoint(a.manager.deps.CrashPoint, config.CrashPointVendorTurnActive)
	return nil
}

func (a *vendorSessionActor) requestClose(reason vendor.CloseReason) error {
	a.closeOnce.Do(func() {
		a.closeMu.Lock()
		a.closeReason = reason
		a.closeMu.Unlock()
		if ended := a.manager.deps.OnSessionEnded; ended != nil {
			ended(a.info.ID)
		}
		a.manager.spawn("close-vendor-session-"+a.info.ID, func(ctx context.Context) error {
			proof, err := a.session.Close(context.WithoutCancel(ctx), reason)
			select {
			case a.closeResults <- actorCloseResult{reason: reason, proof: proof, err: err}:
			case <-a.done:
			}
			return nil
		})
	})
	return nil
}

func (a *vendorSessionActor) requestedCloseReason() vendor.CloseReason {
	a.closeMu.Lock()
	defer a.closeMu.Unlock()
	return a.closeReason
}
