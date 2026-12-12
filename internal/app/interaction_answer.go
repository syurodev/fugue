package app

// The answer path of the interaction service: one answered request resolves
// exactly once, the answer carries the team card decisions (F11.2b), and the
// command dedup makes a retried answer idempotent.

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"slices"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/secretstore"
)

func (s *InteractionService) validateAnswerCmd(cmd *AnswerInteractionCommand) error {
	if !IsLocalPrincipal(cmd.Principal) {
		return errcode.New(errcode.PermissionDenied, "only local principals may answer interaction requests")
	}
	if cmd.CommandID == "" {
		return errcode.New(errcode.InvalidArgument, "command_id is required")
	}
	if cmd.RequestID == "" {
		return errcode.New(errcode.InvalidArgument, "interaction request ID is required")
	}
	if cmd.Incarnation == "" {
		return errcode.New(errcode.InvalidArgument, "incarnation is required")
	}
	if cmd.Incarnation != s.inc {
		return errcode.New(errcode.InteractionStaleIncarnation, "interaction request belongs to a previous incarnation")
	}
	return nil
}

func offeredOutcomesFor(t *interaction.Ticket) []string {
	if t.Relayed {
		return []string{string(interaction.OutcomeAnswered), string(interaction.OutcomeDenied)}
	}
	switch t.Kind {
	case interaction.KindConfirm:
		offers := make([]string, 0, len(t.Offers)+1)
		for _, o := range t.Offers {
			offers = append(offers, string(o))
		}
		if !slices.Contains(t.Offers, interaction.OutcomeDenied) {
			offers = append(offers, string(interaction.OutcomeDenied))
		}
		return offers
	case interaction.KindSelect:
		return []string{string(interaction.OutcomeAllowedOnce), string(interaction.OutcomeDenied)}
	case interaction.KindQuestion:
		return []string{string(interaction.OutcomeAnswered), string(interaction.OutcomeCancelled)}
	default:
		return nil
	}
}

func (s *InteractionService) checkAnswerLimits(cmd *AnswerInteractionCommand, ticket *interaction.Ticket) error {
	outcome := interaction.Outcome(cmd.Outcome)
	offered := offeredOutcomesFor(ticket)
	if !slices.Contains(offered, string(outcome)) {
		return errcode.New(errcode.InteractionOptionNotOffered, "outcome not offered")
	}
	if cmd.OptionID != "" && !hasOption(ticket.Options, cmd.OptionID) {
		return errcode.New(errcode.InteractionOptionNotOffered, "option not offered")
	}
	if outcome == interaction.OutcomeDenied {
		if len(cmd.Text) > interaction.MaxNoteBytes {
			return errcode.New(errcode.InteractionTextTooLarge, "deny note exceeds size limit")
		}
	} else if len(cmd.Text) > interaction.MaxAnswerBytes {
		return errcode.New(errcode.InteractionTextTooLarge, "answer text exceeds size limit")
	}
	return checkAnswerItems(cmd.Answers)
}

func checkAnswerItems(answers []InteractionAnswer) error {
	if len(answers) > interaction.MaxOptions {
		return errcode.New(errcode.InvalidArgument, "number of answers exceeds limit")
	}
	for i := range answers {
		a := &answers[i]
		if len(a.Text) > interaction.MaxAnswerBytes {
			return errcode.New(errcode.InteractionTextTooLarge, "question answer text exceeds size limit")
		}
		if len(a.OptionIDs) > interaction.MaxOptions {
			return errcode.New(errcode.InvalidArgument, "number of selected options exceeds limit")
		}
	}
	return nil
}

// Answer records a human decision for a pending request.
func (s *InteractionService) Answer(ctx context.Context, cmd *AnswerInteractionCommand) (AnswerInteractionResult, error) {
	if err := s.validateAnswerCmd(cmd); err != nil {
		return AnswerInteractionResult{}, err
	}

	s.cmdMu.Lock()
	if prev, ok := s.dedup.Get(cmd.CommandID); ok {
		s.cmdMu.Unlock()
		if prev.RequestID != cmd.RequestID || prev.Outcome != cmd.Outcome {
			return AnswerInteractionResult{}, errcode.New(errcode.InvalidArgument, "command ID was previously used with different request ID or outcome")
		}
		return prev, nil
	}
	if inf, ok := s.inflight[cmd.CommandID]; ok {
		s.cmdMu.Unlock()
		return s.awaitInflight(ctx, cmd, inf)
	}
	inf := &inflightCmd{done: make(chan struct{})}
	s.inflight[cmd.CommandID] = inf
	s.cmdMu.Unlock()

	var (
		res AnswerInteractionResult
		err error
	)
	defer func() {
		s.cmdMu.Lock()
		delete(s.inflight, cmd.CommandID)
		inf.result = res
		inf.err = err
		close(inf.done)
		s.cmdMu.Unlock()
	}()

	res, err = s.executeAnswer(ctx, cmd)
	if err == nil {
		s.dedup.Put(cmd.CommandID, res)
	}
	return res, err
}

func (s *InteractionService) awaitInflight(ctx context.Context, cmd *AnswerInteractionCommand, inf *inflightCmd) (AnswerInteractionResult, error) {
	select {
	case <-inf.done:
		if inf.err != nil {
			return AnswerInteractionResult{}, inf.err
		}
		if inf.result.RequestID != cmd.RequestID || inf.result.Outcome != cmd.Outcome {
			return AnswerInteractionResult{}, errcode.New(errcode.InvalidArgument, "command ID was previously used with different request ID or outcome")
		}
		return inf.result, nil
	case <-ctx.Done():
		return AnswerInteractionResult{}, fmt.Errorf("context canceled: %w", ctx.Err())
	}
}

func (s *InteractionService) executeAnswer(ctx context.Context, cmd *AnswerInteractionCommand) (AnswerInteractionResult, error) {
	ticket, err := s.owner.LookupRequest(cmd.RequestID)
	if err != nil {
		return AnswerInteractionResult{}, errcode.New(errcode.InteractionNotFound, "interaction request not found")
	}
	if ticket.Resolved {
		return AnswerInteractionResult{}, errcode.New(errcode.InteractionAlreadyAnswered, "interaction request has already been answered")
	}
	if lerr := s.checkAnswerLimits(cmd, ticket); lerr != nil {
		return AnswerInteractionResult{}, lerr
	}

	domainAnswers, err := s.resolveDomainAnswers(ctx, cmd, ticket)
	if err != nil {
		return AnswerInteractionResult{}, err
	}
	defer func() {
		for i := range domainAnswers {
			clear(domainAnswers[i].SecretValue)
		}
		for i := range cmd.Answers {
			clear(cmd.Answers[i].SecretValue)
		}
	}()
	decision := &interaction.Decision{
		Incarnation: cmd.Incarnation,
		RequestID:   cmd.RequestID,
		Outcome:     interaction.Outcome(cmd.Outcome),
		OptionID:    cmd.OptionID,
		Text:        cmd.Text,
		Answers:     domainAnswers,
		AnsweredBy:  cmd.Client,
	}

	// A team card or task question card validates before it resolves: an
	// invalid decision must leave it pending with its card still answerable.
	if verr := s.validateBeforeAnswer(ctx, ticket, decision); verr != nil {
		return AnswerInteractionResult{}, verr
	}

	resolvedTicket, err := s.owner.Answer(decision)
	if err != nil {
		return AnswerInteractionResult{}, mapOwnerError(err)
	}

	if serr := s.commitSecretSideEffects(ctx, cmd); serr != nil {
		return AnswerInteractionResult{}, serr
	}

	// The card is resolved, so the decision now applies; a transient store
	// failure is retried, and a permanent one fails the RPC truthfully while
	// the durable state stays pending (fail closed, F11.2b).
	if aerr := s.applyAfterAnswer(ctx, resolvedTicket, decision); aerr != nil {
		return AnswerInteractionResult{}, aerr
	}

	return AnswerInteractionResult{
		RequestID: resolvedTicket.RequestID,
		Outcome:   string(resolvedTicket.Outcome),
	}, nil
}

func (s *InteractionService) resolveDomainAnswers(ctx context.Context, cmd *AnswerInteractionCommand, ticket *interaction.Ticket) ([]interaction.Answer, error) {
	domainAnswers := make([]interaction.Answer, 0, len(cmd.Answers))
	clearOnErr := func() {
		for i := range domainAnswers {
			clear(domainAnswers[i].SecretValue)
		}
	}
	for i := range cmd.Answers {
		ans, err := s.resolveOneAnswer(ctx, cmd, ticket, &cmd.Answers[i])
		if err != nil {
			clearOnErr()
			return nil, err
		}
		domainAnswers = append(domainAnswers, ans)
	}
	return domainAnswers, nil
}

func (s *InteractionService) resolveOneAnswer(ctx context.Context, cmd *AnswerInteractionCommand, ticket *interaction.Ticket, a *InteractionAnswer) (interaction.Answer, error) {
	hasSecretField := a.SecretID != "" || len(a.SecretValue) > 0 || a.SaveSecretName != ""
	if hasSecretField {
		if err := s.validateSecretAnswerUpfront(cmd, ticket, a); err != nil {
			return interaction.Answer{}, err
		}
	}
	secretVal, err := s.resolveSecretAnswerValue(ctx, a)
	if err != nil {
		return interaction.Answer{}, err
	}
	return interaction.Answer{
		QuestionID:  a.QuestionID,
		OptionIDs:   a.OptionIDs,
		Text:        a.Text,
		SecretValue: secretVal,
	}, nil
}

func (s *InteractionService) validateSecretAnswerUpfront(cmd *AnswerInteractionCommand, ticket *interaction.Ticket, a *InteractionAnswer) error {
	if err := requireSecretAppPrincipal(cmd.Principal); err != nil {
		return err
	}
	if a.SaveSecretName != "" && len(a.SecretValue) == 0 {
		return errcode.New(errcode.InvalidArgument, "save_secret_name requires a direct secret_value")
	}
	if a.SecretID != "" && len(a.SecretValue) > 0 {
		return errcode.New(errcode.InvalidArgument, "cannot specify both secret_id and secret_value")
	}
	if cmd.Incarnation != s.inc {
		return errcode.New(errcode.InteractionStaleIncarnation, "interaction request belongs to a previous incarnation")
	}
	if cmd.Outcome != string(interaction.OutcomeAnswered) || !ticket.Relayed || ticket.Kind != interaction.KindQuestion {
		return errcode.New(errcode.InvalidArgument, "secret answers are only valid for answered relayed questions")
	}
	if !isSecretQuestionOnTicket(ticket, a.QuestionID) {
		return errcode.New(errcode.InvalidArgument, "secret answer targets a non-secret or unknown question")
	}
	return s.validateSaveSecretTarget(a)
}

func isSecretQuestionOnTicket(ticket *interaction.Ticket, questionID string) bool {
	for i := range ticket.Questions {
		if ticket.Questions[i].ID == questionID {
			return ticket.Questions[i].Secret
		}
	}
	return false
}

func (s *InteractionService) validateSaveSecretTarget(a *InteractionAnswer) error {
	if a.SaveSecretName == "" {
		return nil
	}
	scopeKind := a.SaveScopeKind
	if scopeKind == "" {
		scopeKind = secretstore.ScopeGlobal
	}
	if err := secretstore.ValidateScope(scopeKind, a.SaveScopeID); err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "validate save secret scope", err)
	}
	if err := secretstore.ValidatePublicName(a.SaveSecretName); err != nil {
		return errcode.Wrap(errcode.CodeOf(err), "validate save secret name", err)
	}
	if s.secretService == nil {
		return errcode.New(errcode.Unavailable, "secret service is unavailable")
	}
	return s.secretService.RequireUnlocked()
}

func (s *InteractionService) resolveSecretAnswerValue(ctx context.Context, a *InteractionAnswer) ([]byte, error) {
	if a.SecretID == "" && len(a.SecretValue) == 0 {
		return nil, nil
	}
	if a.SecretID != "" {
		if s.secretService == nil {
			return nil, errcode.New(errcode.Unavailable, "secret service is unavailable")
		}
		return s.secretService.OpenSecretValue(ctx, a.SecretID)
	}
	return bytes.Clone(a.SecretValue), nil
}

func (s *InteractionService) commitSecretSideEffects(ctx context.Context, cmd *AnswerInteractionCommand) error {
	for i := range cmd.Answers {
		a := &cmd.Answers[i]
		if len(a.SecretValue) == 0 {
			continue
		}
		if err := s.maybeSaveSecretAnswer(ctx, cmd, a); err != nil {
			return err
		}
		if s.transcripts != nil && len(a.SecretValue) >= secretstore.KnownValueMinBytes {
			s.transcripts.AddEphemeralSecret(ctx, a.SecretValue)
		}
	}
	return nil
}

func (s *InteractionService) maybeSaveSecretAnswer(ctx context.Context, cmd *AnswerInteractionCommand, a *InteractionAnswer) error {
	if a.SaveSecretName == "" {
		return nil
	}
	if s.secretService == nil {
		return errcode.New(errcode.Unavailable, "secret service is unavailable")
	}
	scopeKind := a.SaveScopeKind
	if scopeKind == "" {
		scopeKind = secretstore.ScopeGlobal
	}
	_, err := s.secretService.PutSecret(ctx, &PutSecretCommand{
		Principal: cmd.Principal,
		CommandID: cmd.CommandID + ":save:" + a.QuestionID,
		ScopeKind: scopeKind,
		ScopeID:   a.SaveScopeID,
		Name:      a.SaveSecretName,
		Value:     bytes.Clone(a.SecretValue),
	})
	return err
}

func (s *InteractionService) validateBeforeAnswer(ctx context.Context, ticket *interaction.Ticket, decision *interaction.Decision) error {
	return s.dispatchCardHook(ctx, ticket, decision, true)
}

func (s *InteractionService) applyAfterAnswer(ctx context.Context, ticket *interaction.Ticket, decision *interaction.Decision) error {
	return s.dispatchCardHook(ctx, ticket, decision, false)
}

func (s *InteractionService) dispatchCardHook(ctx context.Context, ticket *interaction.Ticket, decision *interaction.Decision, validateOnly bool) error {
	validate, apply, ok := s.resolveCardHooks(ticket)
	if !ok {
		return nil
	}
	if validateOnly {
		return validate(ctx, ticket, decision)
	}
	return apply(ctx, ticket, decision)
}

type cardHookFn func(context.Context, *interaction.Ticket, *interaction.Decision) error

func (s *InteractionService) resolveCardHooks(ticket *interaction.Ticket) (validate, apply cardHookFn, ok bool) {
	switch {
	case s.teamCards != nil && isTeamCard(ticket):
		return s.teamCards.validateTeamCardAnswer, s.teamCards.applyTeamCardAnswer, true
	case s.taskQuestions != nil && isTaskQuestionCard(ticket):
		return s.taskQuestions.validateTaskQuestionAnswer, s.taskQuestions.applyTaskQuestionAnswer, true
	case s.teamDeadlines != nil && isTeamDeadlineCard(ticket):
		return s.teamDeadlines.validateTeamDeadlineAnswer, s.teamDeadlines.applyTeamDeadlineAnswer, true
	case s.teamFinalReviews != nil && isTeamFinalReviewCard(ticket):
		return s.teamFinalReviews.validateTeamFinalReviewAnswer, s.teamFinalReviews.applyTeamFinalReviewAnswer, true
	default:
		return nil, nil, false
	}
}

// ExpireExpired resolves any overdue pending requests and emits resolved events.
func (s *InteractionService) ExpireExpired() []*interaction.Ticket {
	return s.owner.ExpireExpired()
}

// PruneResolved prunes non-relayed resolved tickets past retention TTL.
func (s *InteractionService) PruneResolved() {
	s.owner.PruneResolved()
}

// CancelPending cancels every pending interaction wait on drain.
func (s *InteractionService) CancelPending() {
	s.owner.CancelPending()
}

// CancelTurn closes all pending interaction requests belonging to (sessionID, turnID).
func (s *InteractionService) CancelTurn(sessionID, turnID string) {
	s.owner.CancelTurn(sessionID, turnID)
}

// CancelVendorRequest closes the pending relayed request of one vendor
// request id when the vendor withdrew it.
func (s *InteractionService) CancelVendorRequest(sessionID, vendorRequestID string) {
	s.owner.CancelVendorRequest(sessionID, vendorRequestID)
}

// TakeRelayed delivers a resolved relayed request once.
func (s *InteractionService) TakeRelayed(operationID string) (*interaction.Ticket, error) {
	ticket, err := s.owner.TakeRelayed(operationID)
	if err != nil {
		return nil, mapOwnerError(err)
	}
	return ticket, nil
}

func mapOwnerError(err error) error {
	switch {
	case errors.Is(err, interaction.ErrRequestNotFound) || errors.Is(err, interaction.ErrOperationNotFound):
		return errcode.New(errcode.InteractionNotFound, "interaction request not found")
	case errors.Is(err, interaction.ErrAlreadyAnswered):
		return errcode.New(errcode.InteractionAlreadyAnswered, "interaction request has already been answered")
	case errors.Is(err, interaction.ErrStaleIncarnation):
		return errcode.New(errcode.InteractionStaleIncarnation, "interaction request belongs to a previous incarnation")
	case errors.Is(err, interaction.ErrOptionNotOffered) || errors.Is(err, interaction.ErrOutcomeNotOffered) ||
		errors.Is(err, interaction.ErrSessionGrantDenied) || errors.Is(err, interaction.ErrRelayedGrantDenied):
		return errcode.New(errcode.InteractionOptionNotOffered, "option not offered")
	case errors.Is(err, interaction.ErrTextTooLarge):
		return errcode.New(errcode.InteractionTextTooLarge, "interaction text exceeds size limit")
	default:
		return err
	}
}
