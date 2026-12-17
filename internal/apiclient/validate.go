package apiclient

import (
	"fmt"
	"net/url"
	"path"
	"regexp"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/secrets"
)

var (
	// varRefExact matches a string composed of one or more {{name}} references
	// (with optional whitespace around them), optionally preceded by an HTTP
	// auth scheme prefix such as "Bearer " or "Basic ".
	varRefExact       = regexp.MustCompile(`^(?:(?:[A-Za-z][A-Za-z0-9_-]{0,31}\s+)?\{\{\s*\$?[A-Za-z_][A-Za-z0-9_.-]{0,63}\s*\}\}\s*)+$`)
	varRefAny         = regexp.MustCompile(`\{\{\s*(\$?[A-Za-z_][^}\s]{0,127})\s*\}\}`)
	varNameRe         = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_.-]{0,63}$`)
	uuidRe            = regexp.MustCompile(`(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`)
	urlSchemePrefixRe = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9+.-]*:`)
)

func isSensitiveHeader(name string) bool {
	switch strings.ToLower(strings.TrimSpace(name)) {
	case "authorization", "x-api-key", "cookie", "proxy-authorization":
		return true
	default:
		return false
	}
}

// ValidateRequest validates a Request model, enforcing protocol support,
// schema version, UUID format (when non-empty), and no-secrets-in-files rules.
func ValidateRequest(req *Request) error {
	if err := validateRequestMeta(req); err != nil {
		return err
	}
	if err := validateAuth(req.Auth, true); err != nil {
		return err
	}
	if err := validateVariables(req.Variables); err != nil {
		return err
	}
	return validateRequestTarget(req.Protocol, req.Target)
}

func validateRequestMeta(req *Request) error {
	if req == nil {
		return errcode.New(errcode.APIClientInvalid, "request is required")
	}
	if req.Schema != 0 && req.Schema > CurrentSchemaVersion {
		return errcode.New(errcode.APIClientUnsupportedSchema, fmt.Sprintf("schema version %d is newer than supported version %d; update Fugue to open this file", req.Schema, CurrentSchemaVersion))
	}
	if req.Schema < 0 {
		return errcode.New(errcode.APIClientInvalid, "schema version must be >= 1")
	}
	if req.ID != "" && !uuidRe.MatchString(req.ID) {
		return errcode.New(errcode.APIClientInvalid, "request id must be a valid UUID")
	}
	if strings.TrimSpace(req.Name) == "" {
		return errcode.New(errcode.APIClientInvalid, "request name is required")
	}
	if err := validateNoControl("request name", req.Name); err != nil {
		return err
	}
	if req.Protocol != ProtocolHTTP {
		return errcode.New(errcode.APIClientUnsupportedProtocol, fmt.Sprintf("protocol %q is not supported yet", req.Protocol))
	}
	return nil
}

func validateRequestTarget(protocol string, target Target) error {
	if target == nil {
		return nil
	}
	if t, ok := target.(*HTTPTarget); ok && t == nil {
		return nil
	}
	if target.Protocol() != protocol {
		return errcode.New(errcode.APIClientInvalid, "request target protocol does not match request protocol")
	}
	switch t := target.(type) {
	case HTTPTarget:
		return validateHTTPTarget(&t)
	case *HTTPTarget:
		return validateHTTPTarget(t)
	default:
		return errcode.New(errcode.APIClientUnsupportedProtocol, fmt.Sprintf("protocol %q is not supported yet", protocol))
	}
}

// ValidateFolder validates a Folder (collection.yaml).
func ValidateFolder(f *Folder) error {
	if f == nil {
		return errcode.New(errcode.APIClientInvalid, "folder is required")
	}
	if f.Schema != 0 && f.Schema > CurrentSchemaVersion {
		return errcode.New(errcode.APIClientUnsupportedSchema, fmt.Sprintf("schema version %d is newer than supported version %d; update Fugue to open this file", f.Schema, CurrentSchemaVersion))
	}
	if f.Schema < 0 {
		return errcode.New(errcode.APIClientInvalid, "schema version must be >= 1")
	}
	if err := validateNoControl("folder name", f.Name); err != nil {
		return err
	}
	if err := validateVariables(f.Variables); err != nil {
		return err
	}
	if err := validateAuth(f.Auth, true); err != nil {
		return err
	}
	return validateHeaders(f.Headers)
}

// ValidateEnvironment validates an Environment YAML model:
// env_label is required with no default; secret variables must have secret_ref
// and no value; origins are validated as data-only http/https origins (max 64).
func ValidateEnvironment(env *Environment) error {
	if env == nil {
		return errcode.New(errcode.APIClientInvalid, "environment is required")
	}
	if env.Schema != 0 && env.Schema > CurrentSchemaVersion {
		return errcode.New(errcode.APIClientUnsupportedSchema, fmt.Sprintf("schema version %d is newer than supported version %d; update Fugue to open this file", env.Schema, CurrentSchemaVersion))
	}
	if env.Schema < 0 {
		return errcode.New(errcode.APIClientInvalid, "schema version must be >= 1")
	}
	if strings.TrimSpace(env.Name) == "" {
		return errcode.New(errcode.APIClientInvalid, "environment name is required")
	}
	if err := validateNoControl("environment name", env.Name); err != nil {
		return err
	}
	label, err := NormalizeEnvLabel(env.EnvLabel)
	if err != nil {
		return err
	}
	env.EnvLabel = label
	if !validColor(env.Color) {
		return errcode.New(errcode.APIClientInvalid, "color must be empty or #rrggbb")
	}
	if err := ValidateOrigins(env.Origins); err != nil {
		return err
	}
	return validateEnvVariables(env.Variables)
}

// NormalizeEnvLabel lower-cases and validates an environment label. It is
// required with no default (AC-06, matching DB-06).
func NormalizeEnvLabel(label string) (string, error) {
	label = strings.ToLower(strings.TrimSpace(label))
	if label == "" {
		return "", errcode.New(errcode.APIClientInvalid, "env_label is required")
	}
	if len(label) > MaxLabelRunes {
		return "", errcode.New(errcode.APIClientInvalid, "env_label must be at most 32 characters")
	}
	for _, r := range label {
		if !isLabelChar(r) {
			return "", errcode.New(errcode.APIClientInvalid, "env_label may contain letters, digits and . _ - only")
		}
	}
	return label, nil
}

func isLabelChar(r rune) bool {
	return (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') || r == '.' || r == '_' || r == '-'
}

func validColor(c string) bool {
	if c == "" {
		return true
	}
	if len(c) != 7 || c[0] != '#' {
		return false
	}
	for _, r := range c[1:] {
		if (r < '0' || r > '9') && (r < 'a' || r > 'f') && (r < 'A' || r > 'F') {
			return false
		}
	}
	return true
}

// ValidateOrigins validates environment origin entries (data only in FUG-348).
// Each entry must be an http or https origin with scheme, host, optional valid
// port, and no path, query, fragment or userinfo. At most MaxOrigins (64).
func ValidateOrigins(origins []string) error {
	if len(origins) > MaxOrigins {
		return errcode.New(errcode.APIClientLimitExceeded, fmt.Sprintf("origins exceeds maximum of %d entries", MaxOrigins))
	}
	for i, raw := range origins {
		if err := validateOrigin(raw); err != nil {
			return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("origins[%d]: %s", i, err.Error()))
		}
	}
	return nil
}

func validateOrigin(raw string) error {
	if raw == "" || strings.TrimSpace(raw) != raw {
		return errcode.New(errcode.APIClientInvalid, "origin must not be empty or have surrounding whitespace")
	}
	if err := validateNoControl("origin", raw); err != nil {
		return err
	}
	u, err := url.Parse(raw)
	if err != nil {
		return errcode.New(errcode.APIClientInvalid, "origin is not a valid URL")
	}
	if err := validateOriginParts(u); err != nil {
		return err
	}
	return validateOriginPort(u.Port())
}

func validateOriginParts(u *url.URL) error {
	scheme := strings.ToLower(u.Scheme)
	if scheme != "http" && scheme != "https" {
		return errcode.New(errcode.APIClientInvalid, "origin scheme must be http or https")
	}
	if u.Host == "" || u.Hostname() == "" {
		return errcode.New(errcode.APIClientInvalid, "origin must include a host")
	}
	if u.User != nil {
		return errcode.New(errcode.APIClientInvalid, "origin must not include userinfo")
	}
	if u.Path != "" || u.RawPath != "" {
		return errcode.New(errcode.APIClientInvalid, "origin must not include a path")
	}
	if u.RawQuery != "" || u.ForceQuery || u.Fragment != "" {
		return errcode.New(errcode.APIClientInvalid, "origin must not include query or fragment")
	}
	return nil
}

func validateOriginPort(p string) error {
	if p == "" {
		return nil
	}
	port, err := strconv.Atoi(p)
	if err != nil || port < 1 || port > 65535 {
		return errcode.New(errcode.APIClientInvalid, "origin port must be between 1 and 65535")
	}
	return nil
}

func validateHTTPTarget(t *HTTPTarget) error {
	if t.Method != "" && !isHTTPToken(t.Method) {
		return errcode.New(errcode.APIClientInvalid, "HTTP method must be a valid token")
	}
	if err := validateNoCRLFNUL("request URL", t.URL); err != nil {
		return err
	}
	if _, _, _, hasUser := extractURLUserinfo(t.URL); hasUser {
		return errcode.New(errcode.APIClientContainsSecret, "request URL must not contain userinfo credentials; use Basic auth with a secret variable instead")
	}
	if err := validateQueryParams(t.Query); err != nil {
		return err
	}
	if err := validateHeaders(t.Headers); err != nil {
		return err
	}
	if t.Body != nil {
		if err := validateBody(t.Body); err != nil {
			return err
		}
	}
	return nil
}

func validateQueryParams(query []KeyValue) error {
	for _, q := range query {
		if err := validateNoCRLFNUL("query parameter name", q.Key); err != nil {
			return err
		}
		if err := validateNoCRLFNUL("query parameter "+q.Key, q.Value); err != nil {
			return err
		}
	}
	return nil
}

func isHTTPToken(s string) bool {
	for i := range len(s) {
		c := s[i]
		if (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') {
			continue
		}
		switch c {
		case '!', '#', '$', '%', '&', '\'', '*', '+', '-', '.', '^', '_', '`', '|', '~':
		default:
			return false
		}
	}
	return s != ""
}

// extractURLUserinfo inspects the authority text directly (before url.Parse) so
// templated hosts, invalid percent-escapes, scheme-relative //, malformed
// slashes, and surrounding spaces cannot hide credentials in URLs.
func extractURLUserinfo(raw string) (stripped, user, pass string, hasUser bool) {
	trimmed := strings.TrimSpace(raw)
	if prefix, rest, ok := splitURLAuthorityStart(trimmed); ok {
		if stripped, user, pass, hasUser = extractAuthorityUserinfo(prefix, rest); hasUser {
			return stripped, user, pass, true
		}
	}
	if u, err := url.Parse(trimmed); err == nil && u.User != nil {
		user = u.User.Username()
		pass, _ = u.User.Password()
		u.User = nil
		return u.String(), user, pass, true
	}
	return trimmed, "", "", false
}

func extractAuthorityUserinfo(prefix, rest string) (stripped, user, pass string, hasUser bool) {
	authEnd := strings.IndexAny(rest, `/?#\`)
	authority := rest
	suffix := ""
	if authEnd >= 0 {
		authority = rest[:authEnd]
		suffix = rest[authEnd:]
	}
	at := strings.LastIndexByte(authority, '@')
	if at < 0 {
		return "", "", "", false
	}
	user, pass, _ = strings.Cut(authority[:at], ":")
	if dec, err := url.PathUnescape(user); err == nil {
		user = dec
	}
	return prefix + authority[at+1:] + suffix, user, pass, true
}

func splitURLAuthorityStart(trimmed string) (prefix, rest string, ok bool) {
	if loc := urlSchemePrefixRe.FindStringIndex(trimmed); loc != nil {
		i := loc[1]
		for i < len(trimmed) && (trimmed[i] == '/' || trimmed[i] == '\\') {
			i++
		}
		return trimmed[:i], trimmed[i:], true
	}
	if strings.HasPrefix(trimmed, "//") {
		return "//", trimmed[2:], true
	}
	return "", "", false
}

func validateHeaders(headers []KeyValue) error {
	for _, h := range headers {
		if err := validateNoCRLFNUL("header name", h.Key); err != nil {
			return err
		}
		if err := validateNoCRLFNUL("header "+h.Key, h.Value); err != nil {
			return err
		}
		if isSensitiveHeader(h.Key) && h.Value != "" {
			if err := validateCredentialField("header "+h.Key, h.Value); err != nil {
				return err
			}
		}
	}
	return nil
}

func validateNoCRLFNUL(what, s string) error {
	if strings.ContainsAny(s, "\r\n\x00") {
		return errcode.New(errcode.APIClientInvalid, what+" must not contain CR, LF or NUL")
	}
	return nil
}

func validateAuth(auth *Auth, allowInherit bool) error {
	if auth == nil {
		return nil
	}
	// Validate every credential field regardless of auth.Type because YAML
	// marshaling persists Password, Token and APIKeyValue even when unused.
	if err := validateAllAuthCredentials(auth); err != nil {
		return err
	}
	if auth.Type == "" || auth.Type == AuthNone {
		return nil
	}
	if auth.Type == AuthInherit {
		if !allowInherit {
			return errcode.New(errcode.APIClientInvalid, "auth type inherit is not allowed here")
		}
		return nil
	}
	switch auth.Type {
	case AuthBasic, AuthBearer, AuthAPIKey:
		return nil
	default:
		return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("unsupported auth type %q", auth.Type))
	}
}

func validateAllAuthCredentials(auth *Auth) error {
	if err := validateOptionalCredential("auth.password", auth.Password); err != nil {
		return err
	}
	if err := validateOptionalCredential("auth.token", auth.Token); err != nil {
		return err
	}
	return validateOptionalCredential("auth.api_key_value", auth.APIKeyValue)
}

func validateOptionalCredential(field, val string) error {
	if val == "" {
		return nil
	}
	return validateCredentialField(field, val)
}

// validateCredentialField enforces AC-05 / API-E03: credential fields and
// sensitive headers accept only variable references and never literal secrets.
// It never echoes the rejected value in the error message.
func validateCredentialField(field, value string) error {
	if findings := secrets.Find(value); len(findings) > 0 {
		return errcode.New(
			errcode.APIClientContainsSecret,
			field+" appears to contain a literal secret; replace it with a variable reference such as {{api_token}} backed by a secret variable",
		)
	}
	if !varRefExact.MatchString(strings.TrimSpace(value)) {
		return errcode.New(
			errcode.APIClientContainsSecret,
			field+" must be a variable reference such as {{api_token}} backed by a secret variable, not a literal value",
		)
	}
	return nil
}

func validateBody(b *Body) error {
	switch b.Kind {
	case "", BodyNone, BodyText, BodyJSON, BodyXML, BodyFormURLEncoded, BodyMultipart, BodyFile, BodyGraphQL:
	default:
		return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("unsupported body kind %q", b.Kind))
	}
	if b.BodyFile != "" {
		if !isSafeSideFileName(b.BodyFile) {
			return errcode.New(errcode.APIClientInvalid, "body_file must be a plain file name in the same directory")
		}
	}
	return nil
}

func isSafeSideFileName(name string) bool {
	if name == "" || strings.ContainsAny(name, `/\`) || strings.ContainsRune(name, 0) {
		return false
	}
	clean := path.Clean(name)
	return clean == name && clean != "." && clean != ".."
}
