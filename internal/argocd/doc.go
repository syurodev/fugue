// Package argocd is the engine core of the ArgoCD module (argocd.mdx, H-65):
// the profiles of ArgoCD servers and their sealed store (argocd_profiles), the
// passwords and API tokens handled by save mode, the per-profile sessions for
// the local and api_token modes with their state machine, the HTTP client for
// the settings, version, session and applications endpoints, and the redactor
// that keeps tokens and cookies out of logs and output. It never returns a
// secret and never logs a header value.
//
// The sso_browser mode is reserved in the model and refused by Save until its
// issue lands; there is no cookie jar, no watcher and no agent tool here.
//
// Owner: ArgoCD module (FUG-366). Allowed callers: internal/app, which composes
// the service behind the Host API and supplies the secret store port, and this
// package's tests.
package argocd
