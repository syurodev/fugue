// Package apiclient implements the engine core of the API client module
// (api-client.mdx, H-58): request, folder and environment models, strict YAML
// persistence under .fugue/api/, credential-free validation, variable resolution
// with separate display and send views, and known-values secret redaction.
//
// It never performs network access, never reads process environment variables,
// files outside its FilePort, or commands, and never exposes secret values in
// logs, errors or display views.
//
// Owner: API client module (FUG-348). Allowed callers: internal/app, which
// composes it behind the Host API and supplies the file, secret and app-state
// ports, and this package's tests.
package apiclient
