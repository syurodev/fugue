package database

import "strings"

// The checks below expose the save rules to the ui actions screen, so an agent's
// draft is held to the same rules as the form's Save and never to weaker ones.

// ValidateUser checks a user name.
func ValidateUser(user string) error { return validateIdent("user", user, true) }

// ValidateDatabaseName checks a database name.
func ValidateDatabaseName(name string) error { return validateIdent("database", name, true) }

// ValidateFilePath checks a certificate or key path: absolute or starting with ~/.
func ValidateFilePath(p string) error { return validatePath("path", p) }

// ValidateComment checks a comment.
func ValidateComment(comment string) error {
	return validateText("comment", comment, MaxCommentRunes, true)
}

// IsLoopbackHost reports whether a host is the local machine.
func IsLoopbackHost(host string) bool { return isLoopbackHost(host) }

// ValidateSchemaFilterList checks a comma separated schema filter: at most
// MaxFilterEntries entries, none empty, none padded with spaces, each valid as
// a saved entry.
func ValidateSchemaFilterList(list string) error {
	entries := strings.Split(list, ",")
	for _, e := range entries {
		if e != strings.TrimSpace(e) {
			return invalid("schema filter entries must not start or end with a space")
		}
	}
	return validateList("schema filter", entries, MaxFilterEntries)
}
