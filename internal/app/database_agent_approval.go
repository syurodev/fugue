package app

import (
	"context"
	"strconv"
	"strings"
	"sync"

	"github.com/syurodev/fugue/internal/database"
	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
)

// dbApprover is the Inbox flow of one fugue_db_execute call. It shows the card,
// waits for the user, and keeps the binding the approval was issued for: the
// receipt is claimed against that binding with the digest of what is about to
// run, so an approval opens one statement of one connection of one session, once.
type dbApprover struct {
	inter *InteractionService
	ids   ids.Generator
	// sessionLabel is what the card names the session by.
	sessionLabel string
	// open says the session that asked is still running: an approval given after
	// the session ended is worth nothing.
	open func() bool

	mu      sync.Mutex
	pending map[string]interaction.Binding
}

func newDBApprover(inter *InteractionService, gen ids.Generator, sessionLabel string, open func() bool) *dbApprover {
	return &dbApprover{inter: inter, ids: gen, sessionLabel: sessionLabel, open: open, pending: make(map[string]interaction.Binding)}
}

// Approve implements database.AgentApprover.
func (p *dbApprover) Approve(ctx context.Context, card *database.AgentCard) (string, error) {
	summary, err := p.summary(card)
	if err != nil {
		return "", err
	}
	invocation, err := p.ids.NewID()
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "allocate a database write invocation identity", err)
	}
	binding := interaction.Binding{
		SessionID: card.SessionID, WorkspaceID: card.WorkspaceID,
		InvocationID: invocation, AttemptID: invocation, CheckGeneration: 1,
		ToolName: dbExecuteToolName, ArgsDigest: card.Digest, EnvTag: card.Label,
	}
	operation, err := interaction.NativeOperationKey(invocation, invocation, 1)
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "key the database write confirmation", err)
	}
	// Only a single approval is offered: a write is never granted for a session.
	spec := &interaction.Spec{
		OperationID: operation, Kind: interaction.KindConfirm, Summary: summary, Risk: string(interaction.RiskWrite),
		Offers: []interaction.Outcome{interaction.OutcomeAllowedOnce}, Binding: binding,
	}
	ticket, err := p.inter.Ensure(spec)
	if err != nil {
		return "", err
	}
	if !ticket.Resolved {
		if ticket, err = p.inter.AwaitResolved(ctx, ticket.RequestID); err != nil {
			// The caller is gone: the card must not outlive the call.
			if _, cancelErr := p.inter.owner.InvalidateOperation(operation); cancelErr != nil {
				return "", errcode.Wrap(errcode.Internal, "cancel the abandoned database write card", cancelErr)
			}
			return "", err
		}
	}
	if ticket.Outcome != interaction.OutcomeAllowedOnce || ticket.ReceiptID == "" {
		return "", errcode.New(errcode.DatabaseAgentDenied, "the user did not allow this write")
	}
	p.mu.Lock()
	p.pending[ticket.ReceiptID] = binding
	p.mu.Unlock()
	return ticket.ReceiptID, nil
}

// Claim implements database.AgentApprover: it spends the receipt for digest, and
// for nothing else.
func (p *dbApprover) Claim(token, digest string) error {
	p.mu.Lock()
	binding, ok := p.pending[token]
	delete(p.pending, token)
	p.mu.Unlock()
	if !ok || (p.open != nil && !p.open()) {
		return errcode.New(errcode.DatabaseAgentDenied, "the approval was not issued for this call")
	}
	binding.ArgsDigest = digest
	if _, err := p.inter.owner.ClaimReceipt(token, &binding); err != nil {
		return errcode.New(errcode.DatabaseAgentDenied, "the approval could not be used for this statement")
	}
	return nil
}

// summary is the card: the connection and its label, the kind, the estimate, the
// session and the whole statement. It is never cut; a statement that does not fit
// the card is refused instead.
func (p *dbApprover) summary(card *database.AgentCard) (string, error) {
	var b strings.Builder
	b.WriteString("Agent database write on ")
	b.WriteString(card.ConnectionName)
	b.WriteString(" [" + card.Label + ", " + string(card.Engine) + "]\n")
	b.WriteString("Kind: " + string(card.Kind) + "; ")
	if card.EstimatedRows < 0 {
		b.WriteString("estimate unavailable")
	} else {
		b.WriteString("estimated rows: about " + strconv.FormatInt(card.EstimatedRows, 10))
	}
	b.WriteString("\nSession: " + p.sessionLabel + "\nSQL:\n")
	b.WriteString(card.VisibleSQL)
	if b.Len() > interaction.MaxSummaryBytes {
		return "", errcode.New(errcode.DatabaseAgentRefused,
			"the statement is too long to be shown whole on the approval card ("+strconv.Itoa(interaction.MaxSummaryBytes)+" bytes with its header); split it into smaller statements")
	}
	return b.String(), nil
}
