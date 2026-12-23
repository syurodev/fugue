package app

import (
	"context"
	"fmt"
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const vendorFailureCode = "vendor_failure"

func (a *vendorSessionActor) handleObservation(ctx context.Context, observation *vendor.Observation) error {
	a.observeAccount(observation)
	a.observeActivity(observation)
	a.manager.notifyObservation(a.info.ID)
	if err := a.syncSlashCommands(ctx, observation.Init); err != nil {
		return err
	}
	if err := a.persistInit(ctx, observation.Init); err != nil {
		return err
	}
	if observation.PermissionMode != "" {
		if err := a.syncPermissionMode(ctx); err != nil {
			return err
		}
	}
	if err := a.syncTitle(ctx, observation.Title); err != nil {
		return err
	}
	if err := a.persistObservedItems(ctx, observation.Records); err != nil {
		return err
	}
	if err := a.persistObservedUpdates(ctx, observation.Updates); err != nil {
		return err
	}
	a.publishPartial(observation.Partial)
	if err := a.handleServerRequest(ctx, observation.ServerRequest); err != nil {
		return err
	}
	a.cancelWithdrawnRequest(observation.CancelledRequestID)
	if err := a.persistTurnEnd(ctx, observation.TurnEnd); err != nil {
		return err
	}
	a.resetIdleTimer(ctx)
	return nil
}

// syncSlashCommands records a changed slash command list the vendor reported.
func (a *vendorSessionActor) syncSlashCommands(ctx context.Context, init *vendor.Init) error {
	if init == nil {
		return nil
	}
	commands := slices.Clone(init.SlashCommands)
	if slices.Equal(commands, a.slashCommands) {
		return nil
	}
	a.slashCommands = commands
	a.rememberCommands(commands)
	state, reason := stateToStore(a.state)
	return a.append(ctx, &vendorstore.Event{Type: vendorstore.VendorSessionStateChanged, State: state, WaitingReason: reason})
}

// cancelWithdrawnRequest closes the pending interaction of a request the
// vendor withdrew itself (FUG-260).
func (a *vendorSessionActor) cancelWithdrawnRequest(requestID string) {
	if requestID != "" && a.manager.deps.Relay != nil {
		a.manager.deps.Relay.CancelServerRequest(a.info.ID, requestID)
	}
}

func (a *vendorSessionActor) persistInit(ctx context.Context, init *vendor.Init) error {
	if init == nil || !ids.IsUUID(init.SessionID) || init.SessionID == a.info.ResumeHandle {
		return nil
	}
	if err := a.append(ctx, &vendorstore.Event{Type: vendorstore.VendorSessionStateChanged, ResumeHandle: init.SessionID}); err != nil {
		return err
	}
	a.info.ResumeHandle = init.SessionID
	return nil
}

func (a *vendorSessionActor) persistObservedItems(ctx context.Context, items []transcript.Item) error {
	for i := range items {
		item := items[i]
		if item.TurnID == "" {
			item.TurnID = a.activeTurnID()
		}
		if item.TurnID == "" {
			continue
		}
		wasRunning := a.turns[item.TurnID]
		if err := a.ensureVendorTurnStarted(ctx, item.TurnID); err != nil {
			return err
		}
		if err := a.recordItem(ctx, &item); err != nil {
			return err
		}
		if !wasRunning && a.turns[item.TurnID] {
			config.TriggerCrashPoint(a.manager.deps.CrashPoint, config.CrashPointVendorTurnActive)
		}
	}
	return nil
}

func (a *vendorSessionActor) ensureVendorTurnStarted(ctx context.Context, turnID string) error {
	if !strings.HasPrefix(turnID, "vendor-") || a.turns[turnID] || a.closedVendorTurns[turnID] {
		return nil
	}
	if err := a.append(ctx, &vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: turnID, TurnOrigin: vendorstore.TurnOriginVendor}); err != nil {
		return err
	}
	a.stopIdleTimer()
	a.turns[turnID] = true
	a.logTurnStart(ctx, turnID)
	a.trackTurnSnapshot(turnID, a.beginTurnSnapshot(ctx))
	if _, _, err := vendor.Transition(a.state, vendor.Fact{Kind: vendor.FactVendorTurn}); err != nil {
		return fmt.Errorf("record vendor-origin turn: %w", err)
	}
	a.manager.notifyTurnStarted(a.info.ID)
	return nil
}

func (a *vendorSessionActor) handleServerRequest(ctx context.Context, req *vendor.ServerRequest) error {
	if req == nil {
		return nil
	}
	if err := a.ensureVendorTurnStarted(ctx, req.TurnID); err != nil {
		return err
	}
	if a.manager.deps.Relay != nil {
		reqCopy := *req
		a.manager.spawn("codex-relay-"+a.info.ID, func(taskCtx context.Context) error {
			a.manager.deps.Relay.RelayServerRequest(taskCtx, a.info.ID, &reqCopy, a.session)
			return nil
		})
	}
	return nil
}

func (a *vendorSessionActor) persistObservedUpdates(ctx context.Context, updates []vendor.Update) error {
	for i := range updates {
		update := updates[i]
		if a.manager.deps.Vault.Snapshot().State != vault.StateUnlocked {
			update.After.Content = nil
			update.After.ContentTruncated = false
			update.After.ContentOriginalSize = 0
			update.After.RawTruncated = false
			update.After.RawOriginalSize = 0
		}
		if err := a.manager.deps.Transcripts.UpdateItem(ctx, a.info.ID, a.sequence, &update.Before, &update.After, nil); err != nil {
			if !isUnknownItemUpdate(err) {
				return actorWriteFailure(opUpdateItem, string(update.After.Kind), err)
			}
			a.logSkippedUpdate(ctx, string(update.After.Kind), err)
			continue
		}
		a.sequence++
	}
	return nil
}

func (a *vendorSessionActor) publishPartial(partial *vendor.Partial) {
	if partial != nil && a.manager.deps.Vault.Snapshot().State == vault.StateUnlocked {
		a.manager.deps.Transcripts.StreamItem(a.info.ID, partial.ItemID, 0, transcript.ViewText, partial.Kind, partial.Text)
	}
}

func (a *vendorSessionActor) persistTurnEnd(ctx context.Context, turnEnd *vendor.TurnEnd) error {
	if turnEnd == nil {
		return nil
	}
	outcome, fact, stored := turnOutcome(turnEnd.Outcome)
	failure := storedFailureCode(outcome, turnEnd.Failure)
	if strings.HasPrefix(turnEnd.TurnID, "vendor-") {
		return a.persistVendorTurnEnd(ctx, turnEnd.TurnID, stored, failure)
	}
	return a.persistFugueTurnEnd(ctx, turnEnd.TurnID, fact, stored, failure)
}

// storedFailureCode is the failure code a failed turn is stored with: the
// account-relevant classes (vendor-runtime §11 failed(auth), failed(quota))
// keep their name, every other failure is the generic vendor failure.
func storedFailureCode(outcome vendor.Outcome, class vendor.FailureClass) string {
	failure := failureCode(outcome)
	if failure != "" && (class == vendor.FailureAuth || class == vendor.FailureQuota) {
		return string(class)
	}
	return failure
}

// observeAccount feeds the session's quota, failure and sign-in signals to the
// vendor's account (orchestration §8). It runs before anything is stored, so a
// storage failure never loses one.
func (a *vendorSessionActor) observeAccount(observation *vendor.Observation) {
	accounts := a.manager.deps.Accounts
	if accounts == nil {
		return
	}
	accounts.ObserveAccountQuota(a.info.Vendor, a.info.AccountID, observation.Quota)
	accounts.ObserveAccountFailure(a.info.Vendor, a.info.AccountID, observation.AccountFailure())
}

func turnOutcome(observed string) (vendor.Outcome, vendor.Fact, string) {
	switch observed {
	case string(vendor.OutcomeCompleted):
		return vendor.OutcomeCompleted, vendor.Fact{Kind: vendor.FactTurnCompleted}, vendorstore.OutcomeCompleted
	case string(vendor.OutcomeInterrupted):
		return vendor.OutcomeInterrupted, vendor.Fact{Kind: vendor.FactTurnInterrupted}, vendorstore.OutcomeInterrupted
	default:
		return vendor.OutcomeFailed, vendor.Fact{Kind: vendor.FactTurnFailed, Code: vendorFailureCode}, vendorstore.OutcomeFailed
	}
}

func (a *vendorSessionActor) persistVendorTurnEnd(ctx context.Context, turnID, outcome, failure string) error {
	if !a.turns[turnID] {
		return nil
	}
	if err := a.append(ctx, &vendorstore.Event{Type: vendorstore.VendorTurnEnded, TurnID: turnID, Outcome: outcome, FailureCode: failure}); err != nil {
		return err
	}
	delete(a.turns, turnID)
	a.closedVendorTurns[turnID] = true
	a.logTurnEnd(ctx, turnID, outcome)
	a.cancelTurnInteractions(turnID)
	a.manager.notifyWake(a.info.ID)
	if outcome == vendorstore.OutcomeCompleted {
		a.manager.notifyVendorTurnCompleted(a.info.ID)
	} else if outcome == vendorstore.OutcomeFailed && (failure == string(vendor.FailureQuota) || failure == string(vendor.FailureAuth)) {
		a.manager.notifyTurnFailed(a.info.ID, failure)
	}
	return nil
}

func (a *vendorSessionActor) persistFugueTurnEnd(ctx context.Context, observedTurnID string, fact vendor.Fact, outcome, failure string) error {
	turnID := a.turnID
	if turnID == "" || observedTurnID != turnID {
		return nil
	}
	if a.vaultInterruptTurnID == turnID {
		return a.endVaultLockedTurn(ctx, vendorstore.OutcomeInterrupted, vendor.Fact{Kind: vendor.FactTurnInterrupted})
	}
	if a.userInterruptTurnID == turnID {
		return a.endInterruptedTurn(ctx, turnID, vendorstore.OutcomeInterrupted, vendor.Fact{Kind: vendor.FactTurnInterrupted})
	}
	next, _, err := vendor.Transition(a.state, fact)
	if err != nil {
		return fmt.Errorf("end Fugue turn state: %w", err)
	}
	if err := a.append(ctx, &vendorstore.Event{Type: vendorstore.VendorTurnEnded, TurnID: turnID, Outcome: outcome, FailureCode: failure, State: vendorstore.StateReady}); err != nil {
		return err
	}
	a.state = next
	delete(a.turns, turnID)
	a.turnID = ""
	a.logTurnEnd(ctx, turnID, outcome)
	a.cancelTurnInteractions(turnID)
	if err := a.endAbsorbedVendorTurns(ctx, outcome, failure); err != nil {
		return err
	}
	a.notifyFugueTurnEnd(outcome, failure)
	return a.afterFugueTurn(ctx, outcome)
}

func (a *vendorSessionActor) notifyFugueTurnEnd(outcome, failure string) {
	a.manager.notifyWake(a.info.ID)
	if outcome == vendorstore.OutcomeCompleted {
		a.manager.notifyTurnCompleted(a.info.ID)
	} else if outcome == vendorstore.OutcomeFailed && (failure == string(vendor.FailureQuota) || failure == string(vendor.FailureAuth)) {
		a.manager.notifyTurnFailed(a.info.ID, failure)
	}
}

// endAbsorbedVendorTurns closes the vendor-origin turns still open when a Fugue
// turn ends. A send the vendor absorbed into its own turn shares one result
// frame with it, so that frame ends both; the vendor turn would otherwise stay
// open in the store for good. The turn-completed hook already ran once for the
// Fugue turn, so these closes fire no hook.
func (a *vendorSessionActor) endAbsorbedVendorTurns(ctx context.Context, outcome, failure string) error {
	var open []string
	for id := range a.turns {
		if strings.HasPrefix(id, "vendor-") {
			open = append(open, id)
		}
	}
	slices.Sort(open)
	for _, id := range open {
		if err := a.append(ctx, &vendorstore.Event{Type: vendorstore.VendorTurnEnded, TurnID: id, Outcome: outcome, FailureCode: failure}); err != nil {
			return err
		}
		delete(a.turns, id)
		a.closedVendorTurns[id] = true
		a.logTurnEnd(ctx, id, outcome)
		a.cancelTurnInteractions(id)
	}
	return nil
}

func (a *vendorSessionActor) cancelTurnInteractions(turnID string) {
	if a.manager.deps.Relay != nil && turnID != "" {
		a.manager.deps.Relay.CancelTurn(a.info.ID, turnID)
	}
}

func (a *vendorSessionActor) recordItem(ctx context.Context, item *transcript.Item) error {
	if item.TurnID != "" {
		if a.turnItemCount == nil {
			a.turnItemCount = make(map[string]int)
		}
		a.turnItemCount[item.TurnID]++
	}
	if a.manager.deps.Vault.Snapshot().State != vault.StateUnlocked {
		item.Content = nil
		item.ContentTruncated = false
		item.ContentOriginalSize = 0
		item.RawTruncated = false
		item.RawOriginalSize = 0
	}
	if err := a.manager.deps.Transcripts.RecordItem(ctx, a.info.ID, a.sequence, item, nil); err != nil {
		return actorWriteFailure(opRecordItem, string(item.Kind), err)
	}
	a.sequence++
	return nil
}

func (a *vendorSessionActor) updateItem(ctx context.Context, prev, next *transcript.Item) error {
	if a.manager.deps.Vault.Snapshot().State != vault.StateUnlocked {
		next.Content = nil
		next.ContentTruncated = false
		next.ContentOriginalSize = 0
		next.RawTruncated = false
		next.RawOriginalSize = 0
	}
	if err := a.manager.deps.Transcripts.UpdateItem(ctx, a.info.ID, a.sequence, prev, next, nil); err != nil {
		return actorWriteFailure(opUpdateItem, string(next.Kind), err)
	}
	a.sequence++
	return nil
}

func (a *vendorSessionActor) transition(ctx context.Context, fact vendor.Fact) error {
	next, _, err := vendor.Transition(a.state, fact)
	if err != nil {
		return fmt.Errorf("transition vendor session: %w", err)
	}
	state, reason := stateToStore(next)
	if err := a.append(ctx, &vendorstore.Event{Type: vendorstore.VendorSessionStateChanged, State: state, WaitingReason: reason}); err != nil {
		return err
	}
	a.state = next
	// A session that just turned ready may take its mailbox turn (F11.3b). The
	// unlock notifies the wake before the actors leave waiting(vault_locked),
	// so their own transition has to notify as well.
	if fact.Kind == vendor.FactReady || fact.Kind == vendor.FactUnlocked {
		a.manager.notifyWake(a.info.ID)
	}
	return nil
}

func (a *vendorSessionActor) append(ctx context.Context, event *vendorstore.Event) error {
	if event.Type == vendorstore.VendorTurnEnded {
		// Every turn end passes here, so the closing snapshot and the
		// turn_diff item are written once, before the turn is marked ended.
		a.recordTurnDiff(ctx, event.TurnID)
		// The turn is over, however it ended: nothing of it stays live except
		// the subagents detached from it (FUG-238), which outlive their turn.
		a.activity = vendor.Activity{BackgroundAgents: a.activity.BackgroundAgents}
		a.manager.activity.Set(a.info.ID, a.activity)
		a.dropQueueAfter(event)
	}
	next, err := a.manager.deps.Store.Append(ctx, a.info.ID, a.sequence, event)
	if err != nil {
		return actorWriteFailure(opAppend, event.Type, err)
	}
	if next != a.sequence+1 {
		return actorWriteFailure(opAppend, event.Type, errcode.New(errcode.Internal, "non-contiguous append result"))
	}
	a.sequence = next // committed: a failed publish must not leave the stop record a stale one
	if err := a.manager.deps.Transcripts.PublishCommittedEvent(context.WithoutCancel(ctx), a.info.ID, next); err != nil {
		return actorWriteFailure(opPublishEvent, event.Type, err)
	}
	return nil
}

// SetWakeHook binds the team wake trigger (F11.3b): the hook runs when a
// session may have become able to take a Fugue-origin turn — after its
// process turned ready and after any turn ended.
func (m *VendorSessions) SetWakeHook(hook func(sessionID string)) {
	m.wakeHook = hook
}

func (m *VendorSessions) notifyWake(sessionID string) {
	if m.wakeHook != nil {
		m.wakeHook(sessionID)
	}
}

// SetTurnCompletedHook binds the no-report nudge check (Q-131): runs only
// when a turn ends with OutcomeCompleted.
func (m *VendorSessions) SetTurnCompletedHook(hook func(sessionID string)) {
	m.turnCompletedHook = hook
}

func (m *VendorSessions) notifyTurnCompleted(sessionID string) {
	m.resolveTurnWaiter(sessionID, nil)
	m.notifyVendorTurnCompleted(sessionID)
}

// notifyVendorTurnCompleted runs the completed-turn hook for a turn the vendor
// opened itself. It does not release a send waiter: the waiter belongs to a
// turn Fugue sent, and an unsolicited turn ending first must not end its wait.
func (m *VendorSessions) notifyVendorTurnCompleted(sessionID string) {
	if m.turnCompletedHook != nil {
		m.turnCompletedHook(sessionID)
	}
}

// SetTurnFailedHook binds the quota/auth turn failure handler (F11.6b, Q-149).
func (m *VendorSessions) SetTurnFailedHook(hook func(sessionID, failureCode string)) {
	m.turnFailedHook = hook
}

func (m *VendorSessions) notifyTurnFailed(sessionID, failureCode string) {
	m.resolveTurnWaiter(sessionID, errcode.New(errcode.Unavailable, "reviewer turn failed: "+failureCode))
	if m.turnFailedHook != nil {
		m.turnFailedHook(sessionID, failureCode)
	}
}

// SetTurnStartedHook binds the task turn budget handler (F11.6c, Q-149).
func (m *VendorSessions) SetTurnStartedHook(hook func(sessionID string)) {
	m.turnStartedHook = hook
}

func (m *VendorSessions) notifyTurnStarted(sessionID string) {
	if m.turnStartedHook != nil {
		m.turnStartedHook(sessionID)
	}
}

// SetObservationHook binds the task watchdog silence reset hook (F11.6c, Q-150).
func (m *VendorSessions) SetObservationHook(hook func(sessionID string)) {
	m.observationHook = hook
}

func (m *VendorSessions) notifyObservation(sessionID string) {
	if m.observationHook != nil {
		m.observationHook(sessionID)
	}
}

// SetSessionDiedHook binds the §12 mid-turn exit handler (F11.9): the hook
// runs once when a session's vendor process exited without a requested stop.
func (m *VendorSessions) SetSessionDiedHook(hook func(sessionID string)) {
	m.sessionDiedHook = hook
}

func (m *VendorSessions) notifySessionDied(sessionID string) {
	m.resolveTurnWaiter(sessionID, errcode.New(errcode.Unavailable, "reviewer session exited mid-turn"))
	if m.sessionDiedHook != nil {
		m.sessionDiedHook(sessionID)
	}
}

// syncTitle records a title the vendor reported when it differs from the
// stored one. The title is protected content (INV-09): the store seals it, and
// while the vault is locked it waits in memory and is written on the first
// observation after the unlock. The state-changed event it appends says only
// that the session changed, which is what makes the topic publish it. A closed
// session takes no write.
func (a *vendorSessionActor) syncTitle(ctx context.Context, reported string) error {
	if title := vendor.SanitizeTitle(reported); title != "" {
		a.pendingTitle = title
	}
	if a.pendingTitle == "" || a.state.Kind == vendor.StateClosed {
		return nil
	}
	if a.pendingTitle == a.title {
		a.pendingTitle = ""
		return nil
	}
	if a.manager.deps.Vault.Snapshot().State != vault.StateUnlocked {
		return nil
	}
	state, waiting := stateToStore(a.state)
	if err := a.append(ctx, &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, State: state, WaitingReason: waiting, Title: a.pendingTitle,
	}); err != nil {
		return err
	}
	a.title, a.pendingTitle = a.pendingTitle, ""
	return nil
}
