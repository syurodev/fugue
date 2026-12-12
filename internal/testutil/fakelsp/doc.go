// Package fakelsp is a language server for tests: a test binary that runs
// itself as a server over stdio. A test's TestMain calls MaybeRun first, and
// the test points a server table row at os.Executable with Args.
//
// The modes cover what the host must survive from a server: a normal one, one
// that asks the host to apply an edit, one that never answers, one that
// announces an oversized message, one that dies, and one that sends document
// text where it must not be logged.
//
// Owner: quality gates (docs/quality-gates.md section 6). Allowed callers: test
// files only; the arch tests reject production imports.
package fakelsp
