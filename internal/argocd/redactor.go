package argocd

import (
	"net/http"
	"regexp"
	"slices"
	"strings"
	"sync"

	"github.com/syurodev/fugue/internal/platform/redact"
)

// Redactor masks what must not reach a log, an error or an agent (ARGO-13):
// the token and password values the host currently holds, loaded on receipt and
// removed on clear, and the patterns of values that look like secrets. A
// pattern is a best effort; the known values are the guarantee.
type Redactor struct {
	mu    sync.RWMutex
	known map[string][]string
}

// NewRedactor returns an empty Redactor.
func NewRedactor() *Redactor { return &Redactor{known: make(map[string][]string)} }

// Learn registers values under owner (a profile id) so Redact masks them. It
// replaces what owner registered before.
func (r *Redactor) Learn(owner string, values ...redact.Secret) {
	vs := make([]string, 0, len(values))
	for _, v := range values {
		if raw := v.Reveal(); raw != "" {
			vs = append(vs, raw)
		}
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	if len(vs) == 0 {
		delete(r.known, owner)
		return
	}
	r.known[owner] = vs
}

// Forget removes every value owner registered.
func (r *Redactor) Forget(owner string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	delete(r.known, owner)
}

// Known reports how many values are registered, for tests of the clear paths.
func (r *Redactor) Known() int {
	r.mu.RLock()
	defer r.mu.RUnlock()
	n := 0
	for _, vs := range r.known {
		n += len(vs)
	}
	return n
}

var (
	jwtPattern    = regexp.MustCompile(`eyJ[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]*`)
	bearerPattern = regexp.MustCompile(`(?i)\bbearer\s+[A-Za-z0-9._~+/=-]{8,}`)
	awsPattern    = regexp.MustCompile(`\b(?:AKIA|ASIA)[0-9A-Z]{16}\b`)
	pemPattern    = regexp.MustCompile(`(?s)-----BEGIN [A-Z0-9 ]+-----.*?(?:-----END [A-Z0-9 ]+-----|\z)`)
	pairPattern   = regexp.MustCompile(`(?i)\b((?:password|passwd|secret|token|api[_-]?key)["']?\s*[:=]\s*["']?)[^\s"',;&]+`)
	userinfoRE    = regexp.MustCompile(`(?i)\b([a-z][a-z0-9+.-]*://)[^/\s@]+@`)
)

// Redact returns s with every known value and every secret-looking pattern
// replaced by redact.Mask.
func (r *Redactor) Redact(s string) string {
	if s == "" {
		return s
	}
	r.mu.RLock()
	all := make([]string, 0, len(r.known))
	for _, vs := range r.known {
		all = append(all, vs...)
	}
	r.mu.RUnlock()
	// Longest first, so a value that contains a shorter one is masked whole.
	slices.SortFunc(all, func(a, b string) int { return len(b) - len(a) })
	for _, v := range all {
		s = strings.ReplaceAll(s, v, redact.Mask)
	}
	s = pemPattern.ReplaceAllString(s, redact.Mask)
	s = jwtPattern.ReplaceAllString(s, redact.Mask)
	s = bearerPattern.ReplaceAllString(s, "Bearer "+redact.Mask)
	s = awsPattern.ReplaceAllString(s, redact.Mask)
	s = pairPattern.ReplaceAllString(s, "${1}"+redact.Mask)
	return userinfoRE.ReplaceAllString(s, "${1}"+redact.Mask+"@")
}

// sensitiveHeaders never reach a log (ARGO-13).
var sensitiveHeaders = []string{"Authorization", "Cookie", "Set-Cookie", "Proxy-Authorization"}

// StripSensitiveHeaders returns a copy of h without Authorization, Cookie and
// Set-Cookie, the only form in which headers may be logged.
func StripSensitiveHeaders(h http.Header) http.Header {
	out := h.Clone()
	for _, k := range sensitiveHeaders {
		out.Del(k)
	}
	return out
}
