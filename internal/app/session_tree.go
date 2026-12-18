package app

import (
	"context"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// SessionClosedPageSize is how many closed sessions one step of the fold shows.
const SessionClosedPageSize = 10

// SessionTreeQuery selects one workspace's sidebar.
type SessionTreeQuery struct {
	WorkspaceID string
	// Query keeps the sessions whose title, role, branch, vendor, model or
	// status contains it, plus the leads of the members that match.
	Query string
	// Filtering lists every session with no closed fold.
	Filtering bool
	// Pinned sessions stay in the open part even when closed; Seen are the
	// sessions closed by an error that the user already opened.
	Pinned, Seen []string
	// ClosedExpanded shows the closed fold, ClosedPages pages of it.
	ClosedExpanded bool
	ClosedPages    int
}

// SessionTreeView is the sidebar of one workspace: the tree above the fold and
// the shown part of the closed fold.
type SessionTreeView struct {
	Open            []SessionTreeNode
	Closed          []SessionRow
	ClosedCount     int
	ClosedRemaining int
	// Sequence is the vendor-sessions topic sequence read before the sessions;
	// InteractionSequence the interaction topic sequence read before the pending
	// requests.
	Sequence            EventSeq
	InteractionSequence EventSeq
}

// filterRows keeps the rows that match the query, plus the lead of every
// match, so a member that matches stays under its lead.
func filterRows(rows []SessionRow, query string) []SessionRow {
	q := strings.ToLower(strings.TrimSpace(query))
	if q == "" {
		return rows
	}
	has := func(s string) bool { return strings.Contains(strings.ToLower(s), q) }
	matched := make([]bool, len(rows))
	leads := map[string]bool{}
	for i := range rows {
		r := &rows[i]
		if has(r.Title) || has(r.RoleName) || has(r.Branch) || has(r.Vendor) || has(r.Model) || has(string(r.Status)) {
			matched[i] = true
			leads[r.LeadSessionID] = true
		}
	}
	var out []SessionRow
	for i := range rows {
		if matched[i] || leads[rows[i].SessionID] {
			out = append(out, rows[i])
		}
	}
	return out
}

// splitFold sorts rows into the open part and the folded closed sessions.
// Open sessions always show. A closed session stays open while it failed and
// was not opened yet, is pinned, or leads an open member (so the member keeps
// its place under it).
func splitFold(rows []SessionRow, q *SessionTreeQuery) (open, folded []SessionRow) {
	if q.Filtering {
		return rows, nil
	}
	pinned, seen := toSet(q.Pinned), toSet(q.Seen)
	leadsInUse := map[string]bool{}
	for i := range rows {
		r := &rows[i]
		if !r.Closed && r.LeadSessionID != "" && r.LeadSessionID != r.SessionID {
			leadsInUse[r.LeadSessionID] = true
		}
	}
	for i := range rows {
		r := &rows[i]
		needsLook := r.ClosedByError && !seen[r.SessionID]
		if !r.Closed || needsLook || pinned[r.SessionID] || leadsInUse[r.SessionID] {
			open = append(open, *r)
		} else {
			folded = append(folded, *r)
		}
	}
	return open, folded
}

func toSet(ids []string) map[string]bool {
	out := make(map[string]bool, len(ids))
	for _, id := range ids {
		out[id] = true
	}
	return out
}

// buildSessionTreeView applies the filter, the fold and its paging to the
// workspace's rows and builds the tree of the open part.
func buildSessionTreeView(rows []SessionRow, q *SessionTreeQuery) SessionTreeView {
	var inWorkspace []SessionRow
	for i := range rows {
		if rows[i].WorkspaceID == q.WorkspaceID {
			inWorkspace = append(inWorkspace, rows[i])
		}
	}
	open, folded := splitFold(filterRows(inWorkspace, q.Query), q)
	view := SessionTreeView{Open: buildSessionTree(open), ClosedCount: len(folded)}
	if q.ClosedExpanded {
		shown := min(max(1, q.ClosedPages)*SessionClosedPageSize, len(folded))
		view.Closed = folded[:shown]
		view.ClosedRemaining = len(folded) - shown
	}
	return view
}

// pendingBySession counts the pending requests of each session.
func pendingBySession(requests []PendingInteractionView) map[string]int {
	out := make(map[string]int, len(requests))
	for i := range requests {
		out[requests[i].SessionID]++
	}
	return out
}

// ListSessionTree reads a workspace's sidebar: every session with its status,
// title and status line decided here, grouped branch > lead > members. Pending
// requests come from the interaction service, so a row needing the user reads
// the same as in the inbox.
func (rt *HostRuntime) ListSessionTree(ctx context.Context, principal string, q *SessionTreeQuery) (SessionTreeView, error) {
	if q.WorkspaceID == "" {
		return SessionTreeView{}, errcode.New(errcode.InvalidArgument, "workspace_id is required")
	}
	if rt.vendors == nil {
		return SessionTreeView{}, errcode.New(errcode.Unavailable, "the vendor service is unavailable")
	}
	views, seq, err := rt.vendors.List(ctx, principal)
	if err != nil {
		return SessionTreeView{}, err
	}
	requests, interactionSeq, err := rt.ListPendingInteractions(ctx, principal)
	if err != nil {
		return SessionTreeView{}, err
	}
	view := buildSessionTreeView(buildSessionRows(views, pendingBySession(requests), rt.clk.Now()), q)
	view.Sequence, view.InteractionSequence = seq, interactionSeq
	return view, nil
}
