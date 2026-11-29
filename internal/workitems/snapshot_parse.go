package workitems

import (
	"encoding/json"
	"fmt"
	"strings"
	"time"
)

type mcpToolResultEnvelope struct {
	Content []mcpTextBlock `json:"content"`
}

type mcpTextBlock struct {
	Type string `json:"type"`
	Text string `json:"text"`
}

type jiraIssuePayload struct {
	Key    string            `json:"key"`
	Names  map[string]string `json:"names"`
	Fields map[string]any    `json:"fields"`
}

type jiraStatusPayload struct {
	Name           string `json:"name"`
	StatusCategory struct {
		Key string `json:"key"`
	} `json:"statusCategory"`
}

type jiraAssigneePayload struct {
	DisplayName string `json:"displayName"`
}

// ParseTranscriptSnapshot parses a Jira REST issue JSON payload (either raw or
// wrapped in MCP text content) into a Snapshot with Source=SourceTranscript.
// Malformed or partial payloads return ("", nil, false).
func ParseTranscriptSnapshot(output string, configuredFields []string, fetchedAt time.Time) (string, *Snapshot, bool) {
	rawObj, ok := extractJiraIssueJSON(output)
	if !ok {
		return "", nil, false
	}
	var issue jiraIssuePayload
	if err := json.Unmarshal(rawObj, &issue); err != nil {
		return "", nil, false
	}
	key := strings.TrimSpace(issue.Key)
	if ValidateJiraKey(key) != nil || len(issue.Fields) == 0 {
		return "", nil, false
	}
	title, ok := stringField(issue.Fields, "summary")
	if !ok {
		return "", nil, false
	}
	statusName, statusCat, ok := parseJiraStatusField(issue.Fields["status"])
	if !ok {
		return "", nil, false
	}
	assignee := parseJiraAssigneeField(issue.Fields["assignee"])
	extra := extractConfiguredFields(issue.Fields, issue.Names, configuredFields)

	return key, &Snapshot{
		Source:         SourceTranscript,
		StatusName:     statusName,
		StatusCategory: statusCat,
		FetchedAt:      fetchedAt.UTC(),
		Title:          title,
		Assignee:       assignee,
		Fields:         extra,
	}, true
}

func extractJiraIssueJSON(output string) ([]byte, bool) {
	trimmed := strings.TrimSpace(output)
	if trimmed == "" {
		return nil, false
	}
	if strings.HasPrefix(trimmed, "[") {
		var blocks []mcpTextBlock
		if json.Unmarshal([]byte(trimmed), &blocks) == nil {
			return firstJSONTextBlock(blocks)
		}
		return nil, false
	}
	if !strings.HasPrefix(trimmed, "{") {
		return nil, false
	}
	var env mcpToolResultEnvelope
	if json.Unmarshal([]byte(trimmed), &env) == nil && len(env.Content) > 0 {
		return firstJSONTextBlock(env.Content)
	}
	return []byte(trimmed), true
}

func firstJSONTextBlock(blocks []mcpTextBlock) ([]byte, bool) {
	for _, b := range blocks {
		if b.Type != "text" {
			continue
		}
		t := strings.TrimSpace(b.Text)
		if strings.HasPrefix(t, "{") {
			return []byte(t), true
		}
	}
	return nil, false
}

func stringField(m map[string]any, key string) (string, bool) {
	v, ok := m[key]
	if !ok {
		return "", false
	}
	s, ok := v.(string)
	if !ok {
		return "", false
	}
	s = strings.TrimSpace(s)
	return s, s != ""
}

func parseJiraStatusField(raw any) (string, StatusCategory, bool) {
	if raw == nil {
		return "", "", false
	}
	b, err := json.Marshal(raw)
	if err != nil {
		return "", "", false
	}
	var st jiraStatusPayload
	if json.Unmarshal(b, &st) != nil {
		return "", "", false
	}
	name := strings.TrimSpace(st.Name)
	if name == "" {
		return "", "", false
	}
	cat, ok := mapJiraStatusCategoryKey(st.StatusCategory.Key)
	if !ok {
		return "", "", false
	}
	return name, cat, true
}

func mapJiraStatusCategoryKey(key string) (StatusCategory, bool) {
	switch strings.ToLower(strings.TrimSpace(key)) {
	case "new":
		return StatusTodo, true
	case "indeterminate":
		return StatusInProgress, true
	case "done":
		return StatusDone, true
	default:
		return "", false
	}
}

func parseJiraAssigneeField(raw any) string {
	if raw == nil {
		return ""
	}
	b, err := json.Marshal(raw)
	if err != nil {
		return ""
	}
	var a jiraAssigneePayload
	if json.Unmarshal(b, &a) != nil {
		return ""
	}
	return strings.TrimSpace(a.DisplayName)
}

func extractConfiguredFields(fields map[string]any, names map[string]string, configured []string) map[string]string {
	if len(configured) == 0 || len(names) == 0 {
		return nil
	}
	nameToID := make(map[string]string, len(names))
	for id, display := range names {
		nameToID[strings.TrimSpace(display)] = id
	}
	var out map[string]string
	for _, want := range configured {
		fieldID, ok := nameToID[want]
		if !ok {
			continue
		}
		val, ok := formatJiraFieldValue(fields[fieldID])
		if !ok {
			continue
		}
		if out == nil {
			out = make(map[string]string)
		}
		out[want] = val
	}
	return out
}

func formatJiraFieldValue(raw any) (string, bool) {
	if raw == nil {
		return "", false
	}
	switch v := raw.(type) {
	case string:
		s := strings.TrimSpace(v)
		return s, s != ""
	case float64, bool:
		return fmt.Sprint(v), true
	case map[string]any:
		for _, k := range []string{"displayName", "name", "value"} {
			if s, ok := stringField(v, k); ok {
				return s, true
			}
		}
		return "", false
	default:
		return "", false
	}
}
