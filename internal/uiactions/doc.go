// Package uiactions is the host side of "the agent drives the app" (agent-ui
// UIA-01..22): a registry of the screens an agent may open and the
// non-secret fields it may prefill, and the service behind the three
// fugue_ui_* tools. It validates every request, rate limits it, audits the
// field names and hands the request to the desktop windows of the session's
// workspace through a port. It never saves, deletes, trusts or tests
// anything: it imports no module service, and a module only registers pure
// validators and the read-only lookups the host runs before validating.
//
// Owner: agent-driven UI (FUG-302). Allowed callers: internal/app, which
// composes the registry from the modules and supplies the ports, and this
// package's tests.
package uiactions
