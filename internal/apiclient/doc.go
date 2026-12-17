// Package apiclient implements the engine core of the API client module
// (api-client.mdx, H-58): request, folder and environment models, strict YAML
// persistence under .fugue/api/, credential-free validation, variable resolution
// with separate display and send views, known-values secret redaction, the
// protocol-neutral Transport/Exchange event stream, HTTP/1.1+HTTP/2 transport,
// DNS-pinned egress rules, in-memory cookies, user warnings, and secret binding
// approval checks.
//
// Files, secrets, workspace body files and app state are accessed only through
// injected ports; secrets are never exposed in logs, errors or display views.
//
// Owner: API client module (FUG-348, FUG-349, FUG-350). Allowed callers: internal/app,
// which composes it behind the Host API and supplies the file, secret and
// app-state ports, and this package's tests.
package apiclient
