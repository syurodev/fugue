package vendorstore

import (
	"context"
	"database/sql"
	"errors"
	"fmt"

	"github.com/syurodev/fugue/internal/sealing"
)

// TeamDecisionEvent is one TeamStarted or TeamAmended payload, decrypted.
type TeamDecisionEvent struct {
	Type    TeamEventType
	Payload []byte
}

type sealedDecision struct {
	eventID   string
	eventType TeamEventType
	envelope  []byte
}

type sealedPlan struct {
	keyID         string
	wrapped, spec []byte
	events        []sealedDecision
}

// OpenDecidedPlan reads, in one snapshot, the team's TeamStarted and
// TeamAmended payloads in sequence order and, when taskID is not empty, that
// task's sealed spec, so a spec and the roles it belongs to are never read
// either side of an amendment. It reads only those events and unwraps the
// team key once. It fails closed with vault.ErrLocked when there is something
// to decrypt and the vault is not unlocked.
func (s *Store) OpenDecidedPlan(ctx context.Context, teamID, taskID string) ([]byte, []TeamDecisionEvent, error) {
	plan, err := s.readSealedPlan(ctx, teamID, taskID)
	if err != nil || (plan.spec == nil && len(plan.events) == 0) {
		return nil, nil, err
	}
	snap, err := s.requireUnlockedVault()
	if err != nil {
		return nil, nil, err
	}
	// Unwrap outside WithUnlocked, as openTeamCiphertext does.
	rawKey, err := s.unwrapTeamKey(teamID, plan.keyID, plan.wrapped)
	if err != nil {
		return nil, nil, fmt.Errorf("open decided plan: %w", err)
	}
	defer clear(rawKey)
	var spec []byte
	var out []TeamDecisionEvent
	err = s.vault.WithUnlocked(snap, func() error {
		var openErr error
		spec, out, openErr = plan.open(teamID, taskID, rawKey)
		return openErr
	})
	if err != nil {
		return nil, nil, fmt.Errorf("open decided plan: %w", err)
	}
	return spec, out, nil
}

// open decrypts the plan with the team's unwrapped key.
func (p *sealedPlan) open(teamID, taskID string, rawKey []byte) ([]byte, []TeamDecisionEvent, error) {
	var spec []byte
	if p.spec != nil {
		opened, err := sealing.OpenPayload(teamSpecRecordType, teamID, taskID, "spec", p.keyID, rawKey, p.spec)
		if err != nil {
			return nil, nil, fmt.Errorf("open sealed spec: %w", err)
		}
		spec = opened
	}
	out := make([]TeamDecisionEvent, len(p.events))
	for i, ev := range p.events {
		out[i].Type = ev.eventType
		if len(ev.envelope) == 0 {
			continue
		}
		opened, err := sealing.OpenPayload(teamEventRecordType, teamID, ev.eventID, string(ev.eventType), p.keyID, rawKey, ev.envelope)
		if err != nil {
			return nil, nil, fmt.Errorf("open sealed payload: %w", err)
		}
		out[i].Payload = opened
	}
	return spec, out, nil
}

func (s *Store) readSealedPlan(ctx context.Context, teamID, taskID string) (sealedPlan, error) {
	var plan sealedPlan
	tx, err := s.db.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return plan, fmt.Errorf("%w: begin decided plan read: %w", ErrUnavailable, err)
	}
	defer rollback(ctx, tx)
	err = tx.QueryRowContext(ctx, `SELECT key_id, wrapped_key FROM team_records WHERE team_id = ?`, teamID).
		Scan(&plan.keyID, &plan.wrapped)
	if errors.Is(err, sql.ErrNoRows) {
		return plan, fmt.Errorf("%w: %s", ErrTeamNotFound, teamID)
	}
	if err != nil {
		return plan, fmt.Errorf("query team key: %w", err)
	}
	if taskID != "" {
		err = tx.QueryRowContext(ctx, `SELECT spec_envelope FROM team_tasks WHERE team_id = ? AND task_id = ?`, teamID, taskID).
			Scan(&plan.spec)
		if errors.Is(err, sql.ErrNoRows) {
			return plan, fmt.Errorf("%w: %s", ErrTaskNotFound, taskID)
		}
		if err != nil {
			return plan, fmt.Errorf("query sealed task spec: %w", err)
		}
	}
	plan.events, err = querySealedDecisions(ctx, tx, teamID)
	return plan, err
}

func querySealedDecisions(ctx context.Context, tx *sql.Tx, teamID string) ([]sealedDecision, error) {
	rows, err := tx.QueryContext(ctx, `
		SELECT event_id, event_type, payload_envelope FROM team_task_events
		WHERE team_id = ? AND event_type IN (?, ?) ORDER BY sequence ASC`,
		teamID, string(EventTeamStarted), string(EventTeamAmended))
	if err != nil {
		return nil, fmt.Errorf("query team decisions: %w", err)
	}
	defer closeRows(ctx, rows)
	var out []sealedDecision
	for rows.Next() {
		var ev sealedDecision
		if err := rows.Scan(&ev.eventID, &ev.eventType, &ev.envelope); err != nil {
			return nil, fmt.Errorf("scan team decision: %w", err)
		}
		out = append(out, ev)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate team decisions: %w", err)
	}
	return out, nil
}
