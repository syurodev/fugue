package transcript

import "testing"

func TestParseJiraIssueShapes(t *testing.T) {
	t.Parallel()
	wrapped := `[{"type":"text","text":"{\"key\":\"ABC-12\",\"fields\":{\"summary\":\" Title \",\"status\":{\"name\":\"Done\",\"statusCategory\":{\"key\":\"done\"}}}}"}]`
	enveloped := `{"content":[{"type":"text","text":` + jsonString(jiraIssueOut) + `}]}`
	cases := []struct {
		name string
		out  string
		want JiraCard
		ok   bool
	}{
		{"bare", jiraIssueOut, JiraCard{Key: keyFUG7, Title: "Open the row", StatusName: "In Progress", StatusCategory: catProgress}, true},
		{"mcp text block", wrapped, JiraCard{Key: "ABC-12", Title: "Title", StatusName: "Done", StatusCategory: catDone}, true},
		{"content envelope", enveloped, JiraCard{Key: keyFUG7, Title: "Open the row", StatusName: "In Progress", StatusCategory: catProgress}, true},
		{"bad key", `{"key":"fug-7","fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"new"}}}}`, JiraCard{}, false},
		{"unknown category", `{"key":keyFUG7,"fields":{"summary":"s","status":{"name":"n","statusCategory":{"key":"weird"}}}}`, JiraCard{}, false},
		{"no summary", `{"key":keyFUG7,"fields":{"status":{"name":"n","statusCategory":{"key":"new"}}}}`, JiraCard{}, false},
		{"no fields", `{"key":keyFUG7}`, JiraCard{}, false},
		{"not json", `FUG-7 is open`, JiraCard{}, false},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got, ok := ParseJiraIssue(tc.out)
			if ok != tc.ok || got != tc.want {
				t.Fatalf("ParseJiraIssue = %+v, %v; want %+v, %v", got, ok, tc.want, tc.ok)
			}
		})
	}
}

func jsonString(text string) string { return quoteJSON(text) }

func TestJiraCardOfNeedsAFinishedJiraRead(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name                      string
		tool, status, input, want string
	}{
		{"matching key", tJiraTool, statusSucceeded, `{"issueIdOrKey":"fug-7"}`, keyFUG7},
		{"no input", tJiraTool, statusSucceeded, "", keyFUG7},
		{"input of another issue", tJiraTool, statusSucceeded, `{"issueIdOrKey":"FUG-8"}`, ""},
		{"input that is not a key is not compared", tJiraTool, statusSucceeded, `{"issueIdOrKey":"12345"}`, keyFUG7},
		{"failed", tJiraTool, statusFailed, "", ""},
		{"another tool", "mcp__db__query", statusSucceeded, "", ""},
		{"server name in another case", "mcp__My-Atlassian-Server__getJiraIssue", statusSucceeded, "", keyFUG7},
		{"another jira tool", "mcp__atlassian__searchJira", statusSucceeded, "", ""},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			card, ok := JiraCardOf(tc.tool, tc.status, tc.input, jiraIssueOut)
			if tc.want == "" && ok || tc.want != "" && (!ok || card.Key != tc.want) {
				t.Fatalf("card = %+v, %v; want %q", card, ok, tc.want)
			}
		})
	}
}
