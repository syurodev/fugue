package apiclient

import (
	"context"
	"sync/atomic"
)

func (s *Service) finishPlannedSend(ctx context.Context, in *SendInput, caller CallerKind, plan *sendPlan, emit func(ExchangeEvent) error) error {
	prePin, warnings, err := s.evaluateWarnings(ctx, caller, plan)
	if err != nil {
		s.recordPreExchangeError(ctx, in, plan, err)
		return err
	}
	metaConfirmed := false
	if len(warnings) > 0 {
		digest := warningDigest(plan.display.Method, plan.warnURL, plan.envName, plan.envLabel, warnings)
		if !s.warnTokens.spend(in.WarningConfirmationToken, in.Owner, in.WorkspaceID, digest, s.clk.Now()) {
			return s.emitWarningRequired(in, plan, digest, warnings, emit)
		}
		metaConfirmed = true
	}
	if err := CheckSecretBindings(ctx, in.WorkspaceID, in.RootName, plan.envName, plan.env, &plan.display, s.secretBindings); err != nil {
		s.recordPreExchangeError(ctx, in, plan, err)
		return err
	}
	return s.executeExchange(ctx, in, caller, plan, prePin, metaConfirmed, emit)
}

func (s *Service) wrapHistoryEmit(in *SendInput, plan *sendPlan, prep *preparedSend, emit func(ExchangeEvent) error) (func(ExchangeEvent) error, func(context.Context, *atomic.Bool, error)) {
	col := newHistoryCollector(s.clk.Now().UTC(), in.WorkspaceID, in.Path, plan, prep.redactor)
	wrapped := func(ev ExchangeEvent) error {
		col.observe(&ev)
		return emit(ev)
	}
	finish := func(ctx context.Context, timedOut *atomic.Bool, runErr error) {
		s.recordExchangeHistory(ctx, col, timedOut, runErr)
	}
	return wrapped, finish
}
