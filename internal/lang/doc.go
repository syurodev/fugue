// Package lang answers go to definition through a language server that is
// already installed on the machine (file editor FE-08 to FE-10, §5.3 to §5.4).
//
// It never installs or downloads a server and never builds a command line from
// workspace content: every server is a row of a fixed table with fixed
// arguments, found with exec.LookPath. A server starts lazily, on the first
// request the app makes for its language in a root, and only when the
// workspace has allowed it. It stops after ten minutes without a request, at
// most four run at once, and one that dies is restarted within a bounded
// budget. Nothing runs, and no timer or task exists, until the app asks.
//
// What a server sends is untrusted. A location it returns is checked by the
// workspace's path rules before the app sees it; every request a server sends
// to the host (workspace/applyEdit and the rest) is refused; message sizes and
// result counts are bounded; and no file content or LSP text reaches a log,
// only ids, sizes, method names and error codes.
//
// Owner: file editor (H-61). Allowed callers: internal/app and tests.
package lang
