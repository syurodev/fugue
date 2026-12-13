package workspace

import (
	"path/filepath"
	"regexp"
	"strings"

	"golang.org/x/text/unicode/norm"
)

// newFileName is the one name a new query file may have: letters, digits, dot,
// dash and underscore, at most 64 characters before ".sql", starting with a letter
// or a digit (so no dot file), ending in the .sql extension in any case.
var newFileName = regexp.MustCompile(`^[\p{L}\p{N}][\p{L}\p{N}._-]{0,63}(?i:\.sql)$`)

// checkNewFilePath holds a root-relative path to the rules of CreateFile: a safe
// name, and no folder that is hidden or that holds dependencies.
func checkNewFilePath(rel string) error {
	parts := strings.Split(filepath.ToSlash(rel), "/")
	name := parts[len(parts)-1]
	if !norm.NFC.IsNormalString(name) || !newFileName.MatchString(name) {
		return NewError(ErrCreateInvalid, "the file name must be letters, digits, dot, dash and underscore, start with a letter or digit, and end in .sql")
	}
	for _, folder := range parts[:len(parts)-1] {
		if !safeNewFolder(folder) {
			return NewError(ErrCreateInvalid, "a query file cannot be made in a hidden folder or in node_modules")
		}
	}
	return nil
}

// safeNewFolder says a folder name is neither hidden nor a dependency folder. The
// name is compared as the platform may read it: NFC, lower case, and without the
// trailing dots and spaces Windows drops.
func safeNewFolder(name string) bool {
	folded := strings.ToLower(norm.NFC.String(name))
	if folded == "" || strings.HasPrefix(folded, ".") {
		return false
	}
	trimmed := strings.TrimRight(folded, ". ")
	return trimmed != "" && trimmed != "node_modules"
}
