package transcript

import (
	"encoding/json"
	"strconv"
	"strings"
)

// The error card of a failed tool result (FUG-547): the registry's reader of an MCP error envelope or of a
// result whose status says it failed.

// McpError is the error a failed tool result carries.
type McpError struct {
	Code, Message string
	// Details is the structured details as text; empty when there are none.
	Details string
}

// isFailedStatus is a status that says the call did not succeed.
func isFailedStatus(status string) bool {
	switch status {
	case statusFailed, "error", "errored", statusDenied, "cancelled", "canceled", "timeout":
		return true
	}
	return false
}

const (
	toolFailedText = "Tool execution failed"
	textNull       = "NULL"
)

// ParseMcpError reads a failed tool result or an MCP error envelope: a JSON object with "error" or
// "isError", or any result whose status says it failed.
func ParseMcpError(tool, status, text string) (McpError, bool) {
	obj := plainObject(text)
	if obj != nil {
		if found, ok := errorFromObject(obj, text); ok {
			return found, true
		}
	}
	normalized := strings.ToLower(strings.TrimSpace(status))
	if !isFailedStatus(normalized) {
		return McpError{}, false
	}
	message := firstText(objString(obj, "message"), strings.TrimSpace(text), "Tool "+tool+" "+normalized)
	return McpError{Code: optionalCode(objValue(obj, "code")), Message: message, Details: detailsText(firstValue(objValue(obj, "details"), objValue(obj, "data")))}, true
}

func errorFromObject(obj map[string]any, text string) (McpError, bool) {
	if failure, present := obj["error"]; present && failure != nil && failure != false {
		switch typed := failure.(type) {
		case string:
			return McpError{
				Code: optionalCode(obj["code"]), Message: firstText(strings.TrimSpace(typed), toolFailedText),
				Details: detailsText(firstValue(obj["details"], obj["data"])),
			}, true
		case map[string]any:
			message := strings.TrimSpace(asString(typed["message"]))
			if message == "" {
				message = compactJSON(typed)
			}
			return McpError{
				Code:    firstText(optionalCode(typed["code"]), optionalCode(obj["code"])),
				Message: message,
				Details: detailsText(firstValue(typed["details"], typed["data"], obj["details"], obj["data"])),
			}, true
		}
		return McpError{
			Code: optionalCode(obj["code"]), Message: firstText(strings.TrimSpace(asString(obj["message"])), contentText(obj["content"]), toolFailedText),
			Details: detailsText(firstValue(obj["details"], obj["data"])),
		}, true
	}
	if flag, ok := obj["isError"].(bool); ok && flag {
		message := firstText(strings.TrimSpace(asString(obj["message"])), contentText(obj["content"]), strings.TrimSpace(text), toolFailedText)
		return McpError{Code: optionalCode(obj["code"]), Message: message, Details: detailsText(firstValue(obj["details"], obj["data"]))}, true
	}
	return McpError{}, false
}

// quoteJSON is text as a JSON string literal.
func quoteJSON(text string) string {
	encoded, err := json.Marshal(text)
	if err != nil {
		return `""`
	}
	return string(encoded)
}

// compactJSON is a decoded value as compact JSON; empty when it cannot be written.
func compactJSON(value any) string {
	encoded, err := json.Marshal(value)
	if err != nil {
		return ""
	}
	return string(encoded)
}

// plainObject is the JSON object the text is, or nil. Numbers keep their text.
func plainObject(text string) map[string]any {
	trimmed := strings.TrimSpace(text)
	if trimmed == "" || trimmed[0] != '{' || !jsonDepthWithin(trimmed, MaxNesting) {
		return nil
	}
	dec := json.NewDecoder(strings.NewReader(trimmed))
	dec.UseNumber()
	var obj map[string]any
	if dec.Decode(&obj) != nil || dec.More() {
		return nil
	}
	return obj
}

func objValue(obj map[string]any, key string) any {
	if obj == nil {
		return nil
	}
	return obj[key]
}

func objString(obj map[string]any, key string) string {
	return strings.TrimSpace(asString(objValue(obj, key)))
}

func asString(value any) string {
	text, ok := value.(string)
	if !ok {
		return ""
	}
	return text
}

// firstValue is the first value that is not null, like a chain of "??".
func firstValue(values ...any) any {
	for _, value := range values {
		if value != nil {
			return value
		}
	}
	return nil
}

func firstText(values ...string) string {
	for _, value := range values {
		if value != "" {
			return value
		}
	}
	return ""
}

func optionalCode(value any) string {
	switch typed := value.(type) {
	case string:
		return typed
	case json.Number:
		return typed.String()
	}
	return ""
}

// contentText joins the text blocks of an MCP "content" array.
func contentText(value any) string {
	blocks, ok := value.([]any)
	if !ok {
		return ""
	}
	var parts []string
	for _, block := range blocks {
		if text := strings.TrimSpace(asString(asMap(block)["text"])); text != "" {
			parts = append(parts, text)
		}
	}
	return strings.Join(parts, "\n")
}

// detailsText writes the details as text: a string as itself, anything else as indented JSON.
func detailsText(value any) string {
	switch typed := value.(type) {
	case nil:
		return ""
	case string:
		return typed
	}
	compact := compactJSON(value)
	if indented, ok := indentJSON(compact, MaxIndentBytes); ok {
		return indented
	}
	return compact
}

func formatCount(value int) string {
	digits := strconv.Itoa(value)
	for i := len(digits) - 3; i > 0; i -= 3 {
		digits = digits[:i] + "," + digits[i:]
	}
	return digits
}
