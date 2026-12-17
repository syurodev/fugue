package apiclient

import (
	"fmt"
	"net/url"
	"path"
	"regexp"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/secrets"
)

var (
	// varRefExact matches a string composed of one or more {{name}} references
	// (with optional whitespace around them), optionally preceded by an HTTP
	// auth scheme prefix such as "Bearer " or "Basic ".
	varRefExact = regexp.MustCompile(`^(?:(?:[A-Za-z][A-Za-z0-9_-]{0,31}\s+)?\{\{\s*\$?[A-Za-z_][A-Za-z0-9_.-]{0,63}\s*\}\}\s*)+$`)
	varRefAny   = regexp.MustCompile(`\{\{\s*(\$?[A-Za-z_][^}\s]{0,127})\s*\}\}`)
	varNameRe   = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_.-]{0,63}$`)
	uuidRe      = regexp.MustCompile(`(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`)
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
	if err := validateNoCRLFNUL("request URL", t.URL); err != nil {
		return err
	}
	if t.URL != "" {
		if u, err := url.Parse(t.URL); err == nil && u.User != nil {
			return errcode.New(errcode.APIClientContainsSecret, "request URL must not contain userinfo credentials; use Basic auth with a secret variable instead")
		}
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

func validateVariables(vars []Variable) error {
	seen := make(map[string]bool, len(vars))
	for _, v := range vars {
		if !varNameRe.MatchString(v.Name) {
			return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("invalid variable name %q", v.Name))
		}
		if seen[v.Name] {
			return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("duplicate variable name %q", v.Name))
		}
		seen[v.Name] = true
		if len(secrets.Find(v.Value)) > 0 {
			return errcode.New(
				errcode.APIClientContainsSecret,
				fmt.Sprintf("variable %q appears to contain a literal secret; use a secret variable backed by secret_ref instead", v.Name),
			)
		}
	}
	return nil
}

func validateEnvVariables(vars []EnvVariable) error {
	seen := make(map[string]bool, len(vars))
	for _, v := range vars {
		if !varNameRe.MatchString(v.Name) {
			return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("invalid variable name %q", v.Name))
		}
		if seen[v.Name] {
			return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("duplicate variable name %q", v.Name))
		}
		seen[v.Name] = true
		if err := validateEnvVariable(v); err != nil {
			return err
		}
	}
	return nil
}

func validateEnvVariable(v EnvVariable) error {
	if !v.Secret {
		if v.SecretRef != "" {
			return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("variable %q specifies secret_ref but secret is not true", v.Name))
		}
		if len(secrets.Find(v.Value)) > 0 {
			return errcode.New(
				errcode.APIClientContainsSecret,
				fmt.Sprintf("variable %q appears to contain a literal secret; mark it secret: true with secret_ref instead", v.Name),
			)
		}
		return nil
	}
	if v.Value != "" {
		return errcode.New(errcode.APIClientContainsSecret, fmt.Sprintf("secret variable %q must not have a value; keep only secret_ref", v.Name))
	}
	if strings.TrimSpace(v.SecretRef) == "" {
		return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("secret variable %q must specify secret_ref", v.Name))
	}
	if v.SecretScope != "" && v.SecretScope != "global" && v.SecretScope != "workspace" {
		return errcode.New(errcode.APIClientInvalid, fmt.Sprintf("secret variable %q has invalid secret_scope", v.Name))
	}
	return nil
}

func validateNoControl(what, s string) error {
	if !utf8.ValidString(s) {
		return errcode.New(errcode.APIClientInvalid, what+" must be valid UTF-8")
	}
	for _, r := range s {
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			return errcode.New(errcode.APIClientInvalid, what+" must not contain control or format characters")
		}
	}
	return nil
}
