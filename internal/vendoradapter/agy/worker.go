package agy

import "strings"

// workerUUIDLen is the length of a canonical 8-4-4-4-12 UUID.
const workerUUIDLen = 36

// workerIDFromToolCallID returns the worker UUID when the vendor namespaces a
// tool call id as "<worker-uuid>:<call-id>", and "" for the coordinator's plain
// ids. The wire is untrusted, so only a canonical UUID followed by a colon and
// a non-empty call id counts; anything else yields no label. The result is
// display metadata: callers keep correlating and answering on the full id.
func workerIDFromToolCallID(toolCallID string) string {
	if len(toolCallID) <= workerUUIDLen+1 || toolCallID[workerUUIDLen] != ':' {
		return ""
	}
	candidate := toolCallID[:workerUUIDLen]
	for i := range len(candidate) {
		c := candidate[i]
		switch i {
		case 8, 13, 18, 23:
			if c != '-' {
				return ""
			}
		default:
			if !isHexDigit(c) {
				return ""
			}
		}
	}
	return strings.ToLower(candidate)
}

func isHexDigit(c byte) bool {
	return c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F'
}
