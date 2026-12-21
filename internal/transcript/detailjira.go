package transcript

import (
	"encoding/json"
	"regexp"
	"strings"
)

// What a tool call that reads one Jira issue turns into (task-hub §6.1, §8.2 C2): which tool names read Jira
// and the card fields of its output. Output that is not the expected shape is not a card; the next kind in the
// priority order takes it. Every field is the vendor's data, displayed and never acted on.

// JiraCard is the compact card of a Jira issue read.
type JiraCard struct {
	Key, Title, StatusName string
	// StatusCategory is todo, in_progress or done.
	StatusCategory string
}

var (
	// jiraReadTool is the documented default of the `[[workitems.jira.mcp_tools]]` match list (task-hub §7).
	jiraReadTool = regexp.MustCompile(`(?is)^mcp__.*atlassian.*__getJiraIssue$`)
	jiraIssueKey = regexp.MustCompile(`^[A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}$`)
)

// jiraStatusCategory maps the key Jira gives a status category to the card's; empty for an unknown key.
func jiraStatusCategory(key string) string {
	switch key {
	case "new":
		return "todo"
	case "indeterminate":
		return "in_progress"
	case "done":
		return "done"
	}
	return ""
}

// maxJiraDepth bounds how deep the issue is looked for inside an MCP content envelope.
const maxJiraDepth = 3

func decodeAny(text string) (any, bool) {
	trimmed := strings.TrimSpace(text)
	if trimmed == "" {
		return nil, false
	}
	var value any
	if json.Unmarshal([]byte(trimmed), &value) != nil {
		return nil, false
	}
	return value, true
}

// issueObject is the issue inside plain JSON, or inside an MCP text block that holds one JSON object.
func issueObject(value any, depth int) map[string]any {
	if depth > maxJiraDepth {
		return nil
	}
	switch typed := value.(type) {
	case []any:
		for _, entry := range typed {
			if found := issueObject(entry, depth+1); found != nil {
				return found
			}
		}
	case map[string]any:
		if asMap(typed["fields"]) != nil {
			return typed
		}
		if text, isText := textBlock(typed); isText {
			inner, ok := decodeAny(text)
			if !ok {
				return nil
			}
			return issueObject(inner, depth+1)
		}
		return issueObject(typed["content"], depth+1)
	}
	return nil
}

// textBlock is the text of an MCP block {"type":"text","text":...}.
func textBlock(block map[string]any) (string, bool) {
	if block["type"] != "text" {
		return "", false
	}
	text, ok := block["text"].(string)
	return text, ok
}

func asMap(value any) map[string]any {
	object, ok := value.(map[string]any)
	if !ok {
		return nil
	}
	return object
}

func trimmedString(value any) string {
	text, ok := value.(string)
	if !ok {
		return ""
	}
	return strings.TrimSpace(text)
}

// ParseJiraIssue reads the card fields; false when the output lacks the key, the title, the status or its
// category.
func ParseJiraIssue(output string) (JiraCard, bool) {
	value, ok := decodeAny(output)
	if !ok {
		return JiraCard{}, false
	}
	issue := issueObject(value, 0)
	if issue == nil {
		return JiraCard{}, false
	}
	fields := asMap(issue["fields"])
	status := asMap(fields["status"])
	category := asMap(status["statusCategory"])
	card := JiraCard{
		Key: trimmedString(issue["key"]), Title: trimmedString(fields["summary"]), StatusName: trimmedString(status["name"]),
		StatusCategory: jiraStatusCategory(trimmedString(category["key"])),
	}
	if !jiraIssueKey.MatchString(card.Key) || card.Title == "" || card.StatusName == "" || card.StatusCategory == "" {
		return JiraCard{}, false
	}
	return card, true
}

// JiraCardOf is the card of a finished Jira read, or false for any other call. An output whose key differs
// from the key the input asked for is somebody else's issue: no card.
func JiraCardOf(tool, status, input, output string) (JiraCard, bool) {
	if status == statusFailed || !jiraReadTool.MatchString(tool) {
		return JiraCard{}, false
	}
	card, ok := ParseJiraIssue(output)
	if !ok {
		return JiraCard{}, false
	}
	if requested := requestedJiraKey(input); requested != "" && jiraIssueKey.MatchString(requested) && requested != card.Key {
		return JiraCard{}, false
	}
	return card, true
}

// requestedJiraKey is the issue the call asked for, upper-cased, when its input names one.
func requestedJiraKey(input string) string {
	value, ok := decodeAny(input)
	if !ok {
		return ""
	}
	return strings.ToUpper(trimmedString(asMap(value)["issueIdOrKey"]))
}
