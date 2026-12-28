package main

import (
	"testing"
)

func textColumn(t *testing.T, row map[string]any, column string) string {
	t.Helper()
	text, ok := row[column].(string)
	if !ok {
		t.Fatalf("column %s is %T", column, row[column])
	}
	return text
}
