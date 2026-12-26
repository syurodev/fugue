package workitems

import (
	"strconv"
	"strings"
)

// rpScript is the calls both stores make. Ids are "id-1", "id-2" and so on in
// the order both stores draw them.
func rpScript() []rpOp {
	const (
		local = "id-1"
		jira  = "id-3"
	)
	at := int64(1796119200000)
	link := func(item, ref, source, state string) rpOp {
		return rpOp{Op: "link", Item: item, TargetKind: "session", TargetRef: ref, Source: source, State: state}
	}
	snapshot := func(source, title string, fetched int64) rpOp {
		return rpOp{Op: "snapshot", Item: jira, Source: source, StatusName: "In <Review> & \u2028", Status: "in_progress", FetchedAt: fetched, Title: title, Assignee: rpHostileText, Fields: map[string]string{"b": "2", "a": rpHostileText, "Z": "1"}}
	}
	step := func(content string) rpStep { return rpStep{Content: content} }
	tooMany := make([]rpStep, MaxSteps+1)
	for i := range tooMany {
		tooMany[i] = step(strconv.Itoa(i))
	}
	return []rpOp{
		{Op: "create_local", Workspace: "ws-1", WorkspaceName: "Đội Fugue 2", Title: "  " + rpHostileText + "  "},
		{Op: "create_local", Workspace: "ws-1", WorkspaceName: "renamed", Title: "Second", Status: "done"},
		{Op: "jira", Workspace: "ws-1", Site: " ACME.atlassian.NET ", Key: "AB-1"},
		{Op: "jira", Workspace: "ws-2", Site: rpSite, Key: "AB-1"},
		{Op: "advance", Advance: 1500},
		{Op: "create_local", Workspace: "ws-2", WorkspaceName: "other", Prefix: "OPS", Title: "Third", Status: "in_progress"},
		{Op: "create_local", Workspace: "ws-1", Prefix: "NEW", Title: "Fourth"},
		{Op: "create_local", Workspace: "ws-1", Title: "Fifth"},
		{Op: "create_local", Workspace: " ", Title: "x"},
		{Op: "create_local", Workspace: "ws-1", Title: "   "},
		{Op: "create_local", Workspace: "ws-1", Title: strings.Repeat("é", MaxTitleChars+1)},
		{Op: "create_local", Workspace: "ws-1", Title: "x", Prefix: "bad"},
		{Op: "create_local", Workspace: "ws-1", Title: "x", Status: "blocked"},
		{Op: "jira", Workspace: "ws-1", Site: "a/b", Key: "AB-1"},
		{Op: "jira", Workspace: "ws-1", Site: rpSite, Key: "ab-1"},
		{Op: "jira", Workspace: "", Site: rpSite, Key: "AB-1"},

		snapshot("transcript", "From a transcript", at),
		{Op: "advance", Advance: 1000},
		snapshot("oauth", "Older", at-1),
		snapshot("oauth", "From oauth", at),
		snapshot("transcript", "Same time", at),
		snapshot("oauth", "Same source and time", at),
		snapshot("transcript", "Newer <&> \u2029", at+1),
		{Op: "snapshot", Item: local, Source: "oauth", Status: "todo", Title: "local"},
		{Op: "snapshot", Item: "none", Source: "oauth", Status: "todo", Title: "none"},
		{Op: "snapshot", Item: jira, Source: "other", Status: "todo"},

		link(local, "sess-1", "prompt", "suggested"),
		{Op: "advance", Advance: 10},
		link(local, "sess-1", "branch", "suggested"),
		link(local, "sess-1", "mcp_read", "linked"),
		link(local, "sess-1", "pr", "suggested"),
		link(local, "sess-1", "manual", "linked"),
		{Op: "dismiss", Item: local, TargetKind: "session", TargetRef: "sess-1"},
		{Op: "advance", Advance: 10},
		link(local, "sess-1", "mcp_read", "linked"),
		{Op: "dismiss", Item: local, TargetKind: "branch", TargetRef: "feat/<x>"},
		link(jira, "sess-1", "team_task", "linked"),
		link(jira, "sess-2", "team_proposal", "suggested"),
		link(jira, "sess-2", "manual", "suggested"),
		link("none", "sess-1", "prompt", "linked"),
		link(local, " ", "prompt", "linked"),
		link(local, "s", "nothing", "linked"),
		link(local, "s", "prompt", "dismissed"),
		{Op: "dismiss", Item: local, TargetKind: "nothing", TargetRef: "s"},

		{Op: "roots", Item: local, Rev: 1, Roots: []string{" repo-b ", "repo-a", "repo-b"}},
		{Op: "roots", Item: local, Rev: 1, Roots: []string{"repo-a"}},
		{Op: "roots", Item: local, Rev: 2, Roots: []string{"repo-a", "other"}},
		{Op: "roots", Item: local, Rev: 2, Roots: []string{" "}},
		{Op: "roots", Item: "none", Rev: 1},

		{Op: "steps", Item: local, Rev: 2, Steps: []rpStep{step("  first " + rpHostileText), {Content: "second", Done: true}}},
		{Op: "advance", Advance: 10},
		{Op: "get", Item: local},
		{Op: "steps", Item: local, Rev: 3, Steps: []rpStep{{StepID: "kept", Content: "kept", Done: true}, step("new")}},
		{Op: "steps", Item: local, Rev: 3},
		{Op: "steps", Item: local, Rev: 4, Steps: []rpStep{step(strings.Repeat("é", MaxStepChars+1))}},
		{Op: "steps", Item: local, Rev: 4, Steps: tooMany},
		{Op: "steps", Item: "none", Rev: 1},

		{Op: "note", Item: local, Rev: 1, Markdown: "not yet"},
		{Op: "note", Item: local, Markdown: "# Note\n\n" + rpHostileText},
		{Op: "note", Item: local, Markdown: "stale"},
		{Op: "note", Item: local, Rev: 1, Markdown: "second"},
		{Op: "note", Item: local, Rev: 2, Markdown: strings.Repeat("a", MaxNoteBytes+1)},
		{Op: "note", Item: "none", Markdown: "x"},

		{Op: "status", Item: local, Rev: 4, Status: "in_progress"},
		{Op: "status", Item: local, Rev: 4, Status: "done"},
		{Op: "status", Item: jira, Rev: 1, Status: "done"},
		{Op: "status", Item: "none", Rev: 1, Status: "done"},
		{Op: "status", Item: local, Rev: 5, Status: "nothing"},
		{Op: "advance", Advance: 10},
		{Op: "archive", Item: "id-2", Rev: 1},
		{Op: "archive", Item: "id-2", Rev: 1},
		{Op: "archive", Item: "id-4", Rev: 1},
		{Op: "advance", Advance: 10},
		{Op: "restore", Item: "id-4", Rev: 2},
		{Op: "restore", Item: "none", Rev: 2},
		{Op: "pr_updated", Item: local},
		{Op: "pr_updated", Item: "none"},

		{Op: "lock"},
		{Op: "create_local", Workspace: "ws-1", Title: "locked"},
		{Op: "snapshot", Item: jira, Source: "oauth", Status: "todo", FetchedAt: at + 9, Title: "locked"},
		{Op: "steps", Item: local, Rev: 5, Steps: []rpStep{step("locked")}},
		{Op: "note", Item: local, Rev: 2, Markdown: "locked"},
		{Op: "jira", Workspace: "ws-1", Site: rpSite, Key: "OPS-2"},
		link("id-4", "sess-9", "prompt", "linked"),
		{Op: "status", Item: "id-2", Rev: 2, Status: "todo"},
		{Op: "roots", Item: "id-2", Rev: 3, Roots: []string{"repo-z"}},
		{Op: "unlock"},
	}
}

// rpReads is what both stores answer about the database the script left.
func rpReads() []rpOp {
	reads := []rpOp{
		{Op: "topic"},
		{Op: "changes"},
		{Op: "changes", After: 7},
		{Op: "changes", After: 100000},
		{Op: "list"},
		{Op: "list", Archived: true},
		{Op: "list", View: "mine"},
		{Op: "list", View: "all", Workspace: "ws-2"},
		{Op: "list", Status: "todo"},
		{Op: "list", Limit: 2},
		{Op: "list", Cursor: "!"},
		{Op: "walk", Limit: 2, Archived: true},
		{Op: "walk", Limit: 1},
		{Op: "board", Workspace: "ws-1"},
		{Op: "board", Workspace: "ws-2"},
		{Op: "board", Workspace: "ws-9"},
		{Op: "find_local", Key: " OPS-1 "},
		{Op: "find_local", Workspace: "ws-9", Key: "OPS-1"},
		{Op: "find_jira", Key: "AB-1"},
		{Op: "find_jira", Key: " "},
		{Op: "known"},
		{Op: "get", Item: "none"},
	}
	for i := 1; i <= 12; i++ {
		reads = append(reads, rpOp{Op: "get", Item: "id-" + strconv.Itoa(i)})
	}
	return reads
}
