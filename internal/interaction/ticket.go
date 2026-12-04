package interaction

import (
	"bytes"
	"slices"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// effectiveOffers reports the effective offers for a spec: relayed requests
// permit only answered or denied (interaction §7).
func effectiveOffers(spec *Spec) []Outcome {
	if spec.Relayed {
		return []Outcome{OutcomeAnswered, OutcomeDenied}
	}
	return spec.Offers
}

func sameSpec(t *Ticket, spec *Spec) bool {
	if t.Kind != spec.Kind || t.Risk != spec.Risk || t.GrantScopeLabel != spec.GrantScopeLabel ||
		t.Binding != spec.Binding || t.Relayed != spec.Relayed ||
		t.Summary != spec.Summary || t.Detail != spec.Detail || t.Body != spec.Body {
		return false
	}
	if !slices.Equal(t.Offers, effectiveOffers(spec)) || !slices.Equal(t.Options, spec.Options) {
		return false
	}
	return sameQuestions(t.Questions, spec.Questions)
}

func sameQuestions(a, b []Question) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i].ID != b[i].ID || a[i].Question != b[i].Question || a[i].Header != b[i].Header || a[i].MultiSelect != b[i].MultiSelect || a[i].Secret != b[i].Secret {
			return false
		}
		if !slices.Equal(a[i].Options, b[i].Options) {
			return false
		}
	}
	return true
}

func hasOption(options []Option, id string) bool {
	return slices.ContainsFunc(options, func(opt Option) bool {
		return opt.ID == id
	})
}

func cloneTicket(t *Ticket) *Ticket {
	cp := *t
	cp.Offers = slices.Clone(t.Offers)
	cp.Options = slices.Clone(t.Options)
	cp.Questions = cloneQuestions(t.Questions)
	cp.Answers = cloneAnswers(t.Answers, false)
	return &cp
}

func cloneTicketForRelay(t *Ticket) *Ticket {
	cp := cloneTicket(t)
	cp.Answers = cloneAnswers(t.Answers, true)
	return cp
}

func cloneQuestions(questions []Question) []Question {
	if questions == nil {
		return nil
	}
	out := make([]Question, len(questions))
	for i := range questions {
		out[i] = questions[i]
		out[i].Options = slices.Clone(questions[i].Options)
	}
	return out
}

func cloneAnswers(answers []Answer, includeSecret bool) []Answer {
	if answers == nil {
		return nil
	}
	out := make([]Answer, len(answers))
	for i := range answers {
		out[i] = answers[i]
		out[i].OptionIDs = slices.Clone(answers[i].OptionIDs)
		if includeSecret {
			out[i].SecretValue = bytes.Clone(answers[i].SecretValue)
		} else {
			out[i].SecretValue = nil
		}
	}
	return out
}

func clearSecretAnswers(answers []Answer) {
	for i := range answers {
		if len(answers[i].SecretValue) > 0 {
			clear(answers[i].SecretValue)
			answers[i].SecretValue = nil
		}
	}
}

func (o *Owner) isTicketDoneLocked(t *Ticket, now time.Time) bool {
	if !t.ResolvedAt.IsZero() && now.Sub(t.ResolvedAt) >= ResolvedRetentionTTL {
		return true
	}
	if t.ReceiptID == "" {
		return false
	}
	r, ok := o.receipts[t.ReceiptID]
	if !ok || r.Claimed {
		return true
	}
	return !r.ExpiresAt.IsZero() && !now.Before(r.ExpiresAt)
}

func (o *Owner) pruneTicketsLocked(now time.Time) {
	// Ticket retention cannot make progress before the earliest eviction deadline.
	if !o.nextResolvedPrune.IsZero() && now.Before(o.nextResolvedPrune) {
		return
	}
	o.nextResolvedPrune = time.Time{}
	for reqID, ticket := range o.byRequest {
		if !ticket.Resolved {
			continue
		}
		if o.isTicketDoneLocked(ticket, now) {
			clearSecretAnswers(ticket.Answers)
			delete(o.byRequest, reqID)
			delete(o.byOperation, ticket.OperationID)
			continue
		}
		o.scheduleResolvedPruneLocked(ticketPruneDeadline(ticket, o.receipts, now))
	}
}

func ticketPruneDeadline(ticket *Ticket, receipts map[string]*Receipt, now time.Time) time.Time {
	deadline := ticket.ResolvedAt.Add(ResolvedRetentionTTL)
	if ticket.ReceiptID == "" {
		return deadline
	}
	receipt, ok := receipts[ticket.ReceiptID]
	if !ok || receipt.Claimed {
		return now
	}
	if !receipt.ExpiresAt.IsZero() && receipt.ExpiresAt.Before(deadline) {
		return receipt.ExpiresAt
	}
	return deadline
}

func (o *Owner) scheduleResolvedPruneLocked(deadline time.Time) {
	if o.nextResolvedPrune.IsZero() || deadline.Before(o.nextResolvedPrune) {
		o.nextResolvedPrune = deadline
	}
}

func (o *Owner) markResolvedLocked(ticket *Ticket, now time.Time, outcome Outcome) {
	o.removePendingLocked(ticket)
	ticket.Resolved = true
	ticket.ResolvedAt = now
	ticket.Outcome = outcome
	deadline := now.Add(ResolvedRetentionTTL)
	if ticket.ReceiptID != "" {
		if receipt, ok := o.receipts[ticket.ReceiptID]; ok && !receipt.ExpiresAt.IsZero() && receipt.ExpiresAt.Before(deadline) {
			deadline = receipt.ExpiresAt
		}
	}
	o.scheduleResolvedPruneLocked(deadline)
}

func (o *Owner) pruneReceiptsLocked(now time.Time) {
	// Receipt retention cannot make progress before the earliest receipt deadline.
	if !o.nextReceiptPrune.IsZero() && now.Before(o.nextReceiptPrune) {
		return
	}
	o.nextReceiptPrune = time.Time{}
	for id, r := range o.receipts {
		deadline, expired := receiptPruneDeadline(r, now)
		if expired {
			delete(o.receipts, id)
			continue
		}
		o.scheduleReceiptPruneLocked(deadline)
	}
}

func receiptPruneDeadline(receipt *Receipt, now time.Time) (time.Time, bool) {
	if !receipt.ExpiresAt.IsZero() && !now.Before(receipt.ExpiresAt) {
		return time.Time{}, true
	}
	if receipt.Claimed {
		if !receipt.ClaimedAt.IsZero() && now.Sub(receipt.ClaimedAt) >= ResolvedRetentionTTL {
			return time.Time{}, true
		}
		if !receipt.ClaimedAt.IsZero() {
			return receipt.ClaimedAt.Add(ResolvedRetentionTTL), false
		}
		return time.Time{}, false
	}
	if !receipt.IssuedAt.IsZero() && now.Sub(receipt.IssuedAt) >= ResolvedRetentionTTL {
		return time.Time{}, true
	}
	if receipt.IssuedAt.IsZero() {
		return time.Time{}, false
	}
	deadline := receipt.IssuedAt.Add(ResolvedRetentionTTL)
	if !receipt.ExpiresAt.IsZero() && receipt.ExpiresAt.Before(deadline) {
		deadline = receipt.ExpiresAt
	}
	return deadline, false
}

func (o *Owner) scheduleReceiptPruneLocked(deadline time.Time) {
	if deadline.IsZero() {
		return
	}
	if o.nextReceiptPrune.IsZero() || deadline.Before(o.nextReceiptPrune) {
		o.nextReceiptPrune = deadline
	}
}

func (o *Owner) pruneResolvedLocked(now time.Time) {
	o.pruneTicketsLocked(now)
	o.pruneReceiptsLocked(now)
}

// PruneResolved evicts resolved tickets (including undelivered relayed tickets)
// whose receipt has been claimed/expired or whose retention TTL has elapsed.
func (o *Owner) PruneResolved() {
	o.mu.Lock()
	defer o.mu.Unlock()
	o.pruneResolvedLocked(o.clock.Now().UTC())
}

// EntryCounts returns the number of tickets and receipts currently held in memory.
func (o *Owner) EntryCounts() (byRequest, byOperation, receipts int) {
	o.mu.Lock()
	defer o.mu.Unlock()
	return len(o.byRequest), len(o.byOperation), len(o.receipts)
}

func (c *Config) incarnationID() (string, error) {
	if c.Incarnation != "" {
		return c.Incarnation, nil
	}
	id, err := c.IDs.NewID()
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "generate interaction incarnation failed", err)
	}
	return id, nil
}
