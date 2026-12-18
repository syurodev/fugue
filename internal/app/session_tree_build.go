package app

import (
	"sort"
	"strings"
)

// SessionTreeNodeKind says what a tree row stands for.
type SessionTreeNodeKind string

// The tree node kinds.
const (
	SessionNodeBranch  SessionTreeNodeKind = "branch"
	SessionNodeLead    SessionTreeNodeKind = "lead"
	SessionNodeMember  SessionTreeNodeKind = "member"
	SessionNodeSession SessionTreeNodeKind = "session"
)

// SessionTreeNode is one row of a workspace's tree: branch > team lead > members.
type SessionTreeNode struct {
	// Key is unique in the workspace and stable across updates.
	Key  string
	Kind SessionTreeNodeKind
	// Level is the depth in the tree, from 1.
	Level int
	// Session is set on a lead, member or lone row, never on a branch row.
	Session *SessionRow
	// Branch and WorktreeFolder are set on a branch row.
	Branch         string
	WorktreeFolder string
	Children       []SessionTreeNode
	// MemberCount and Combined are set on a lead row.
	MemberCount int
	Combined    SessionRowState
	// SessionCount is set on a branch row: its sessions, members included.
	SessionCount int
}

// combineStates is the one state that stands for a group: whatever needs the
// user first, then a failure, then work in progress, then waiting, then ready.
// Closed sessions do not count; a group of only closed sessions is closed.
func combineStates(states []SessionRowState) SessionRowState {
	for _, want := range []SessionRowState{
		SessionRowStateNeedsApproval, SessionRowStateFailed, SessionRowStateRunning, SessionRowStateWaiting, SessionRowStateReady,
	} {
		for _, s := range states {
			if s == want {
				return want
			}
		}
	}
	return SessionRowStateClosed
}

// folderName is the last folder of a path, whatever the separator; empty for an
// empty path.
func folderName(path string) string {
	parts := strings.FieldsFunc(path, func(r rune) bool { return r == '/' || r == '\\' })
	if len(parts) == 0 {
		return ""
	}
	return parts[len(parts)-1]
}

func branchKey(branch, worktree string) string {
	if worktree == "" {
		return "b:" + branch
	}
	return "b:" + branch + "@" + worktree
}

// byRoleThenID orders the members of a team so a row does not jump each time a
// member works.
func byRoleThenID(a, b *SessionRow) bool {
	if ra, rb := strings.ToLower(a.RoleName), strings.ToLower(b.RoleName); ra != rb {
		return ra < rb
	}
	if a.RoleName != b.RoleName {
		return a.RoleName < b.RoleName
	}
	return a.SessionID < b.SessionID
}

type branchGroup struct {
	branch, worktree string
	nodes            []SessionTreeNode
}

// teamIndex answers which sessions of one workspace are leads and members.
type teamIndex struct {
	byID    map[string]*SessionRow
	members map[string][]*SessionRow
}

func isLead(s *SessionRow) bool { return s.LeadSessionID == "" || s.LeadSessionID == s.SessionID }

// leadOf is the lead a member sits under; nil for a lead, a lone session and a
// member whose lead is gone or is itself a member.
func (t *teamIndex) leadOf(s *SessionRow) *SessionRow {
	if isLead(s) {
		return nil
	}
	if lead := t.byID[s.LeadSessionID]; lead != nil && isLead(lead) {
		return lead
	}
	return nil
}

func newTeamIndex(rows []SessionRow) *teamIndex {
	t := &teamIndex{byID: make(map[string]*SessionRow, len(rows)), members: map[string][]*SessionRow{}}
	for i := range rows {
		t.byID[rows[i].SessionID] = &rows[i]
	}
	for i := range rows {
		if lead := t.leadOf(&rows[i]); lead != nil {
			t.members[lead.SessionID] = append(t.members[lead.SessionID], &rows[i])
		}
	}
	return t
}

// buildSessionTree groups a workspace's sessions, which come newest activity
// first; that order is kept for branches (by their newest session) and for the
// lead and lone rows inside a branch. Members sit under their lead, ordered by
// role name then id. A member whose lead is not in the list (gone, or in
// another workspace) is a lone session under its own branch. Sessions with no
// known branch have no branch row: they come last.
func buildSessionTree(rows []SessionRow) []SessionTreeNode {
	teams := newTeamIndex(rows)
	var order []string
	groups := map[string]*branchGroup{}
	var ungrouped []SessionTreeNode
	for i := range rows {
		s := &rows[i]
		if teams.leadOf(s) != nil {
			continue
		}
		node := topNode(s, teams.members[s.SessionID])
		if s.Branch == "" {
			ungrouped = append(ungrouped, node)
			continue
		}
		key := branchKey(s.Branch, s.WorktreePath)
		g := groups[key]
		if g == nil {
			g = &branchGroup{branch: s.Branch, worktree: s.WorktreePath}
			groups[key] = g
			order = append(order, key)
		}
		g.nodes = append(g.nodes, node)
	}

	out := make([]SessionTreeNode, 0, len(order)+len(ungrouped))
	for _, key := range order {
		out = append(out, branchNode(key, groups[key]))
	}
	return append(out, ungrouped...)
}

// topNode is the row of a lead (with its members) or of a lone session; its
// level is 2 under a branch row and 1 without one.
func topNode(s *SessionRow, own []*SessionRow) SessionTreeNode {
	level := 1
	if s.Branch != "" {
		level = 2
	}
	if len(own) > 0 {
		return leadNode(s, own, level)
	}
	return SessionTreeNode{Key: "s:" + s.SessionID, Kind: SessionNodeSession, Level: level, Session: s}
}

func branchNode(key string, g *branchGroup) SessionTreeNode {
	count := 0
	for i := range g.nodes {
		count += 1 + len(g.nodes[i].Children)
	}
	return SessionTreeNode{
		Key: key, Kind: SessionNodeBranch, Level: 1, Branch: g.branch, WorktreeFolder: folderName(g.worktree),
		SessionCount: count, Children: g.nodes,
	}
}

func leadNode(lead *SessionRow, own []*SessionRow, level int) SessionTreeNode {
	sorted := append([]*SessionRow(nil), own...)
	sort.SliceStable(sorted, func(a, b int) bool { return byRoleThenID(sorted[a], sorted[b]) })
	states := make([]SessionRowState, 1, 1+len(sorted))
	states[0] = lead.RowState
	children := make([]SessionTreeNode, 0, len(sorted))
	for _, m := range sorted {
		states = append(states, m.RowState)
		children = append(children, SessionTreeNode{Key: "s:" + m.SessionID, Kind: SessionNodeMember, Level: level + 1, Session: m})
	}
	return SessionTreeNode{
		Key: "l:" + lead.SessionID, Kind: SessionNodeLead, Level: level, Session: lead,
		MemberCount: len(sorted), Combined: combineStates(states), Children: children,
	}
}
