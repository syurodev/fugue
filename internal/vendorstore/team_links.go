package vendorstore

import (
	"context"
	"fmt"
)

// TeamLink is how one session belongs to a team, for the session list
// (FUG-230): the team, the session that leads it and the role name the task
// gave this session. It carries no brief, goal or other protected content.
type TeamLink struct {
	TeamID        string
	LeadSessionID string
	RoleName      string
}

// SessionTeamLinks reads the team link of every session that runs a team task,
// keyed by session id, in one query so a session list stays cheap. A session
// that ran several attempts keeps the newest task's link. When sessionID is
// not empty only that session is read.
func (s *Store) SessionTeamLinks(ctx context.Context, sessionID string) (map[string]TeamLink, error) {
	rows, err := s.db.QueryContext(ctx,
		`SELECT t.session_id, t.team_id, r.session_id, t.catalog_role
		FROM team_tasks t JOIN team_records r ON r.team_id = t.team_id
		WHERE t.session_id <> '' AND (? = '' OR t.session_id = ?)
		ORDER BY t.created_at, t.task_id`, sessionID, sessionID)
	if err != nil {
		return nil, fmt.Errorf("%w: query the session team links: %w", ErrUnavailable, err)
	}
	defer closeRows(ctx, rows)
	out := map[string]TeamLink{}
	for rows.Next() {
		var id string
		var link TeamLink
		if err = rows.Scan(&id, &link.TeamID, &link.LeadSessionID, &link.RoleName); err != nil {
			return nil, fmt.Errorf("%w: read a session team link: %w", ErrUnavailable, err)
		}
		out[id] = link
	}
	if err = rows.Err(); err != nil {
		return nil, fmt.Errorf("%w: read the session team links: %w", ErrUnavailable, err)
	}
	return out, nil
}
