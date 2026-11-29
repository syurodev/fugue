// Package workitems is the single write-path owner for work items, roots,
// Jira snapshots, soft links, checklist steps, notes, local key boards,
// vault sealing, and key detection (task-hub.mdx §2-§7, TH-10).
//
// Owner: workitems.
// Allowed callers: internal/app and this package's tests.
package workitems
