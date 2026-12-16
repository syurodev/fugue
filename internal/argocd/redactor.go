package argocd

import (
	"net/http"
	"regexp"
	"slices"
	"strings"
	"sync"

	"github.com/syurodev/fugue/internal/platform/redact"
)

// Kinds of value a profile can have registered. They are separate so that
// replacing one (a fresh token after a relogin) never unmasks another (the
// password still held in RAM).
const (
	kindToken    = "token"    // the live session token
	kindLogin    = "login"    // the secret in use for one login attempt
	kindMemory   = "memory"   // the UNTIL_RESTART copy in RAM
	kindProvided = "provided" // the ProvideSecret copy in RAM
)

// Redactor masks what must not reach a log, an error or an agent (ARGO-13):
// the token and password values the host currently holds, loaded on receipt and
// removed when they are wiped, and the patterns of values that look like
// secrets. A pattern is a best effort; the known values are the guarantee.
type Redactor struct {
	mu    sync.RWMutex
	known map[string]map[string]string
}

// NewRedactor returns an empty Redactor.
func NewRedactor() *Redactor { return &Redactor{known: make(map[string]map[string]string)} }

// Learn registers value under owner (a profile id) and kind so Redact masks it.
// It replaces only what owner registered under the same kind.
func (r *Redactor) Learn(owner, kind string, value redact.Secret) {
	raw := value.Reveal()
	if raw == "" {
		r.ForgetKind(owner, kind)
		return
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.known[owner] == nil {
		r.known[owner] = make(map[string]string)
	}
	r.known[owner][kind] = raw
}

// ForgetKind removes the value owner registered under kind.
func (r *Redactor) ForgetKind(owner, kind string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	delete(r.known[owner], kind)
	if len(r.known[owner]) == 0 {
		delete(r.known, owner)
	}
}

// Forget removes every value owner registered.
func (r *Redactor) Forget(owner string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	delete(r.known, owner)
}

// Reset removes every registered value.
func (r *Redactor) Reset() {
	r.mu.Lock()
	defer r.mu.Unlock()
	clear(r.known)
}

// Known reports how many values are registered, for tests of the clear paths.
func (r *Redactor) Known() int {
	r.mu.RLock()
	defer r.mu.RUnlock()
	n := 0
	for _, kinds := range r.known {
		n += len(kinds)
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
	for _, kinds := range r.known {
		for _, v := range kinds {
			all = append(all, v)
		}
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

// StripSensitiveHeaders returns a copy of h without Authorization, Cookie and
// Set-Cookie, the only form in which headers may be logged.
func StripSensitiveHeaders(h http.Header) http.Header {
	out := h.Clone()
	// These never reach a log (ARGO-13).
	for _, k := range []string{"Authorization", "Cookie", "Set-Cookie", "Proxy-Authorization"} {
		out.Del(k)
	}
	return out
}
