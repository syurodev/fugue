package workitems

import (
	"context"
	"database/sql"
	"errors"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// LinkItem creates or updates a soft link on a work item.
// Under TH-04 / TH-E02, a dismissed link never returns to linked when a
// non-manual source matches again; only LinkSourceManual may relink it.
func (s *Store) LinkItem(ctx context.Context, in *LinkInput) (Link, error) {
	if err := validateLinkInput(in); err != nil {
		return Link{}, err
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return Link{}, errcode.Wrap(errcode.Internal, "begin link item", txErr)
	}
	defer rollbackQuietly(tx)

	workspaceID, existErr := ensureItemExistsTx(ctx, tx, in.ItemID)
	if existErr != nil {
		return Link{}, existErr
	}

	now := s.clk.Now().UTC()
	cur, found, qErr := queryExistingLinkTx(ctx, tx, in.ItemID, in.TargetKind, in.TargetRef)
	if qErr != nil {
		return Link{}, qErr
	}
	if !found {
		return s.insertNewLinkTx(ctx, tx, workspaceID, in, now)
	}

	// TH-04 / TH-E02 owner rule: dismissed links never return to linked unless
	// explicitly relinked by the user's manual source.
	if cur.State == LinkStateDismissed && in.Source != LinkSourceManual {
		if commitErr := tx.Commit(); commitErr != nil {
			return Link{}, errcode.Wrap(errcode.Internal, "commit dismissed link noop", commitErr)
		}
		return cur, nil
	}

	return s.updateExistingLinkTx(ctx, tx, workspaceID, &cur, in, now)
}

func validateLinkInput(in *LinkInput) error {
	if in == nil || strings.TrimSpace(in.ItemID) == "" || strings.TrimSpace(in.TargetRef) == "" {
		return errInvalidArg("item_id and target_ref are required")
	}
	if !isValidTargetKind(in.TargetKind) || !isValidLinkSource(in.Source) {
		return errInvalidArg("invalid target_kind or source")
	}
	if in.State != LinkStateLinked && in.State != LinkStateSuggested {
		return errInvalidArg("link state must be linked or suggested")
	}
	return nil
}

func queryExistingLinkTx(ctx context.Context, tx *sql.Tx, itemID string, kind LinkTargetKind, ref string) (Link, bool, error) {
	var cur Link
	var tk, src, st string
	var firstMS, lastMS int64
	err := tx.QueryRowContext(ctx,
		`SELECT link_id, item_id, target_kind, target_ref, source, state, first_at, last_at
		 FROM work_item_links WHERE item_id = ? AND target_kind = ? AND target_ref = ?`,
		itemID, string(kind), ref,
	).Scan(&cur.LinkID, &cur.ItemID, &tk, &cur.TargetRef, &src, &st, &firstMS, &lastMS)
	if errors.Is(err, sql.ErrNoRows) {
		return Link{}, false, nil
	}
	if err != nil {
		return Link{}, false, errcode.Wrap(errcode.Internal, "query existing link", err)
	}
	cur.TargetKind = LinkTargetKind(tk)
	cur.Source = LinkSource(src)
	cur.State = LinkState(st)
	cur.FirstAt = time.UnixMilli(firstMS).UTC()
	cur.LastAt = time.UnixMilli(lastMS).UTC()
	return cur, true, nil
}

func (s *Store) insertNewLinkTx(ctx context.Context, tx *sql.Tx, workspaceID string, in *LinkInput, now time.Time) (Link, error) {
	linkID, idErr := s.ids.NewID()
	if idErr != nil {
		return Link{}, errcode.Wrap(errcode.Internal, "generate link id", idErr)
	}
	nowMS := now.UnixMilli()
	if _, insErr := tx.ExecContext(ctx,
		`INSERT INTO work_item_links (link_id, item_id, target_kind, target_ref, source, state, first_at, last_at)
		 VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
		linkID, in.ItemID, string(in.TargetKind), in.TargetRef, string(in.Source), string(in.State), nowMS, nowMS,
	); insErr != nil {
		return Link{}, errcode.Wrap(errcode.Internal, "insert work item link", insErr)
	}
	ch, evErr := appendEventTx(ctx, tx, in.ItemID, workspaceID, EventLinked, now)
	if evErr != nil {
		return Link{}, evErr
	}
	if commitErr := tx.Commit(); commitErr != nil {
		return Link{}, errcode.Wrap(errcode.Internal, "commit link item", commitErr)
	}
	s.emitChange(&ch)
	return Link{
		LinkID: linkID, ItemID: in.ItemID, TargetKind: in.TargetKind, TargetRef: in.TargetRef,
		Source: in.Source, State: in.State, FirstAt: now, LastAt: now,
	}, nil
}

func (s *Store) updateExistingLinkTx(ctx context.Context, tx *sql.Tx, workspaceID string, cur *Link, in *LinkInput, now time.Time) (Link, error) {
	nextState, nextSource := cur.State, cur.Source
	if in.Source == LinkSourceManual {
		nextState, nextSource = in.State, LinkSourceManual
	} else if cur.State == LinkStateSuggested && in.State == LinkStateLinked {
		nextState, nextSource = LinkStateLinked, in.Source
	}
	if _, updErr := tx.ExecContext(ctx,
		`UPDATE work_item_links SET source = ?, state = ?, last_at = ? WHERE link_id = ?`,
		string(nextSource), string(nextState), now.UnixMilli(), cur.LinkID,
	); updErr != nil {
		return Link{}, errcode.Wrap(errcode.Internal, "update work item link", updErr)
	}
	changed := nextState != cur.State || nextSource != cur.Source
	var ch Change
	if changed {
		var evErr error
		ch, evErr = appendEventTx(ctx, tx, in.ItemID, workspaceID, EventLinked, now)
		if evErr != nil {
			return Link{}, evErr
		}
	}
	if commitErr := tx.Commit(); commitErr != nil {
		return Link{}, errcode.Wrap(errcode.Internal, "commit update link", commitErr)
	}
	if changed {
		s.emitChange(&ch)
	}
	cur.Source, cur.State, cur.LastAt = nextSource, nextState, now
	return *cur, nil
}

// DismissLink marks a link as dismissed with source=manual (TH-04).
func (s *Store) DismissLink(ctx context.Context, in DismissInput) (Link, error) {
	if strings.TrimSpace(in.ItemID) == "" || strings.TrimSpace(in.TargetRef) == "" || !isValidTargetKind(in.TargetKind) {
		return Link{}, errInvalidArg("item_id, target_kind, and target_ref are required")
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return Link{}, errcode.Wrap(errcode.Internal, "begin dismiss link", txErr)
	}
	defer rollbackQuietly(tx)

	workspaceID, existErr := ensureItemExistsTx(ctx, tx, in.ItemID)
	if existErr != nil {
		return Link{}, existErr
	}

	now := s.clk.Now().UTC()
	linkID, firstMS, err := s.upsertDismissedLinkTx(ctx, tx, in, now.UnixMilli())
	if err != nil {
		return Link{}, err
	}
	ch, evErr := appendEventTx(ctx, tx, in.ItemID, workspaceID, EventLinkDismissed, now)
	if evErr != nil {
		return Link{}, evErr
	}
	if commitErr := tx.Commit(); commitErr != nil {
		return Link{}, errcode.Wrap(errcode.Internal, "commit dismiss link", commitErr)
	}
	s.emitChange(&ch)
	return Link{
		LinkID: linkID, ItemID: in.ItemID, TargetKind: in.TargetKind, TargetRef: in.TargetRef,
		Source: LinkSourceManual, State: LinkStateDismissed, FirstAt: time.UnixMilli(firstMS).UTC(), LastAt: now,
	}, nil
}

func (s *Store) upsertDismissedLinkTx(ctx context.Context, tx *sql.Tx, in DismissInput, nowMS int64) (string, int64, error) {
	var linkID string
	var firstMS int64
	err := tx.QueryRowContext(ctx,
		`SELECT link_id, first_at FROM work_item_links WHERE item_id = ? AND target_kind = ? AND target_ref = ?`,
		in.ItemID, string(in.TargetKind), in.TargetRef,
	).Scan(&linkID, &firstMS)
	switch {
	case errors.Is(err, sql.ErrNoRows):
		var idErr error
		linkID, idErr = s.ids.NewID()
		if idErr != nil {
			return "", 0, errcode.Wrap(errcode.Internal, "generate dismissed link id", idErr)
		}
		firstMS = nowMS
		if _, insErr := tx.ExecContext(ctx,
			`INSERT INTO work_item_links (link_id, item_id, target_kind, target_ref, source, state, first_at, last_at)
			 VALUES (?, ?, ?, ?, 'manual', 'dismissed', ?, ?)`,
			linkID, in.ItemID, string(in.TargetKind), in.TargetRef, firstMS, nowMS,
		); insErr != nil {
			return "", 0, errcode.Wrap(errcode.Internal, "insert dismissed link", insErr)
		}
		return linkID, firstMS, nil
	case err != nil:
		return "", 0, errcode.Wrap(errcode.Internal, "query link for dismiss", err)
	default:
		if _, updErr := tx.ExecContext(ctx,
			`UPDATE work_item_links SET source = 'manual', state = 'dismissed', last_at = ? WHERE link_id = ?`,
			nowMS, linkID,
		); updErr != nil {
			return "", 0, errcode.Wrap(errcode.Internal, "update dismissed link", updErr)
		}
		return linkID, firstMS, nil
	}
}
