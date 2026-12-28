package main

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/testutil"
)

// The scripted vendor that reads a Jira issue, and the repository and fake gh
// it runs beside (FUG-628).

const (
	// contractTracker makes the scripted vendor read the issue ACME-11.
	contractTracker = "contract tracker"
	trackerBranch   = "feat/ACME-20"
	trackerConfig   = jiraConfig + "fields = [\"Sprint\"]\n\n[[workitems.jira.mcp_tools]]\n" +
		"match = \"mcp__*atlassian*__getJiraIssue\"\nkey_input = \"issueIdOrKey\"\n"
)

// playContractTracker is the vendor's side; it plays nothing for a line that
// does not ask for it.
func playContractTracker(line string) bool {
	if !strings.Contains(line, contractTracker) {
		return false
	}
	const (
		session = `,"session_id":"` + failureUXSessionLine + `"}`
		issue   = `{"key":"ACME-11","names":{"customfield_1":"Sprint"},"fields":{"summary":"Tracked <title>",` +
			`"status":{"name":"In Review","statusCategory":{"key":"indeterminate"}},` +
			`"assignee":{"displayName":"someone"},"customfield_1":"12"}}`
	)
	emitFailureUXLine(`{"type":"assistant","message":{"id":"msg-tracker","type":"message","role":"assistant",` +
		`"model":"fake-model","content":[{"type":"tool_use","id":"toolu_tracker",` +
		`"name":"mcp__atlassian__getJiraIssue","input":{"issueIdOrKey":"ACME-11"}}]}` + session)
	emitFailureUXLine(`{"type":"user","message":{"role":"user","content":[{"type":"tool_result",` +
		`"tool_use_id":"toolu_tracker","content":` + quoted(issue) + `}]}` + session)
	emitFailureUXText("the issue is read")
	emitFailureUXLine(`{"type":"result","subtype":"success","is_error":false,"result":"read","stop_reason":"end_turn",` +
		`"num_turns":1` + session)
	return true
}

// seedTracker makes the root of seedVendor a repository on a branch with a key,
// and puts a gh on the PATH of the host that knows one request of it.
func seedTracker(t *testing.T, dataDir string) {
	t.Helper()
	seedVendor(t, dataDir)
	home := filepath.Dir(dataDir)
	// A commit, so that both hosts record the branch of the session: git names
	// none for a repository without one.
	repo := filepath.Join(home, "repo")
	initGitRepo(t, repo)
	runGit(t, repo, "checkout", "-b", trackerBranch)
	list := `[{"number":7,"url":"https://github.com/acme/app/pull/7","title":"Ship ACME-21 <now>","state":"OPEN",` +
		`"isDraft":false,"headRefName":"` + trackerBranch + `","reviewDecision":"APPROVED",` +
		`"statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"}],` +
		`"updatedAt":"2026-01-02T03:04:05Z"}]`
	script := "#!/bin/sh\ncase \"$1\" in\nauth) exit 0 ;;\npr) printf '%s\\n' '" + list + "' ;;\n*) exit 1 ;;\nesac\n"
	testutil.WriteExecutable(t, filepath.Join(home, "b", "gh"), []byte(script))
}
