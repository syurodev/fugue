package database

import (
	"net/netip"
	"path/filepath"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func invalid(msg string) error { return errcode.New(errcode.DatabaseInvalidConnection, msg) }

// defaultPort is the standard port of an engine.
func defaultPort(e Engine) int {
	if e == EngineMySQL {
		return 3306
	}
	return 5432
}

// isLoopbackHost reports a host that is the local machine: "localhost" or a
// loopback address. It decides the default SSL mode (DB-06 owner decision).
func isLoopbackHost(host string) bool {
	if strings.EqualFold(host, "localhost") {
		return true
	}
	addr, err := netip.ParseAddr(host)
	return err == nil && addr.IsLoopback()
}

// hasControlOrFormat reports a control character or a format character such as
// a bidi override.
func hasControlOrFormat(s string) bool {
	for _, r := range s {
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			return true
		}
	}
	return false
}

// validateText checks a free text field: valid UTF-8, at most max runes, no
// control or format characters (newline and tab are allowed when multiline).
func validateText(what, s string, maxRunes int, multiline bool) error {
	if !utf8.ValidString(s) || utf8.RuneCountInString(s) > maxRunes {
		return invalid(what + " must be valid UTF-8 of at most " + strconv.Itoa(maxRunes) + " characters")
	}
	for _, r := range s {
		if multiline && (r == '\n' || r == '\t') {
			continue
		}
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			return invalid(what + " must not contain control or format characters")
		}
	}
	return nil
}

// ValidateName checks a connection name: 1..100 runes, printable, no leading or
// trailing space.
func ValidateName(name string) error {
	if name == "" {
		return invalid("name must not be empty")
	}
	if err := validateText("name", name, MaxNameRunes, false); err != nil {
		return err
	}
	if name != strings.TrimSpace(name) {
		return invalid("name must not start or end with a space")
	}
	return nil
}

// ValidateHost checks a host name or IP address with the allowlist of the SSH
// module: letters, digits and . - _ : only, no leading "-".
func ValidateHost(host string) error {
	if host == "" || len(host) > MaxHostBytes {
		return invalid("host must be 1..253 characters")
	}
	if host[0] == '-' {
		return invalid("host must not start with '-'")
	}
	if strings.IndexFunc(host, func(r rune) bool { return !isHostChar(r) }) >= 0 {
		return invalid("host may contain letters, digits and . - _ : only")
	}
	if strings.Contains(host, ":") {
		if _, err := netip.ParseAddr(host); err != nil {
			return invalid("host with ':' must be an IPv6 address")
		}
	}
	return nil
}

// isHostChar is the host allowlist: ASCII letters and digits, ".", "-", "_" and
// ":" (for IPv6).
func isHostChar(c rune) bool {
	return c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '.' || c == '-' || c == '_' || c == ':'
}

func validateIdent(what, s string, required bool) error {
	if s == "" {
		if required {
			return invalid(what + " must not be empty")
		}
		return nil
	}
	if len(s) > MaxIdentBytes {
		return invalid(what + " must be at most 128 bytes")
	}
	return validateText(what, s, MaxIdentBytes, false)
}

// validatePath checks a certificate or key path: absolute or starting with ~/.
func validatePath(what, p string) error {
	if p == "" {
		return nil
	}
	if len(p) > MaxPathBytes || !utf8.ValidString(p) || hasControlOrFormat(p) {
		return invalid(what + " must be a valid path of at most 4096 bytes")
	}
	if !strings.HasPrefix(p, "~/") && !filepath.IsAbs(p) {
		return invalid(what + " must be absolute or start with ~/")
	}
	return nil
}

// ValidateScope checks a scope.
func ValidateScope(s Scope) error {
	switch s.Kind {
	case ScopeGlobal:
		if s.WorkspaceID != "" {
			return invalid("a global connection has no workspace id")
		}
	case ScopeWorkspace:
		if s.WorkspaceID == "" || len(s.WorkspaceID) > MaxScopeIDBytes || !utf8.ValidString(s.WorkspaceID) || hasControlOrFormat(s.WorkspaceID) {
			return invalid("a workspace connection needs a workspace id of at most 128 bytes")
		}
	default:
		return invalid("scope must be global or workspace")
	}
	return nil
}

// normalizeLabel lower-cases and checks the environment label. It is required:
// a new connection has no default (DB-06). A label is 1..32 characters of
// letters, digits, "." "_" and "-".
func normalizeLabel(label string) (string, error) {
	label = strings.ToLower(strings.TrimSpace(label))
	if label == "" {
		return "", invalid("an environment label is required")
	}
	if len(label) > MaxLabelRunes {
		return "", invalid("environment label must be at most 32 characters")
	}
	if strings.IndexFunc(label, func(r rune) bool { return !isLabelChar(r) }) >= 0 {
		return "", invalid("environment label may contain letters, digits and . _ - only")
	}
	return label, nil
}

func isLabelChar(r rune) bool {
	return r >= 'a' && r <= 'z' || r >= '0' && r <= '9' || r == '.' || r == '_' || r == '-'
}

func isHexDigit(r rune) bool {
	return r >= '0' && r <= '9' || r >= 'a' && r <= 'f' || r >= 'A' && r <= 'F'
}

func validColor(c string) bool {
	if c == "" {
		return true
	}
	if len(c) != 7 || c[0] != '#' {
		return false
	}
	return strings.IndexFunc(c[1:], func(r rune) bool { return !isHexDigit(r) }) < 0
}

func validateList(what string, list []string, maxEntries int) error {
	if len(list) > maxEntries {
		return invalid(what + " has too many entries")
	}
	for _, e := range list {
		if e == "" || len(e) > MaxPatternBytes {
			return invalid(what + " entries must be 1..512 bytes")
		}
		if err := validateText(what+" entry", e, MaxPatternBytes, false); err != nil {
			return err
		}
	}
	return nil
}

// normalize validates every field of c the caller controls and sets the stored
// form: the default port, the default SSL mode, a lower-case label.
func normalize(c *Connection) error {
	if err := validateIdentity(c); err != nil {
		return err
	}
	var err error
	if c.EnvLabel, err = normalizeLabel(c.EnvLabel); err != nil {
		return err
	}
	if !validColor(c.Color) {
		return invalid("color must be empty or #rrggbb")
	}
	if err := validateText("comment", c.Comment, MaxCommentRunes, true); err != nil {
		return err
	}
	if err := validateList("schema filter", c.SchemaFilter, MaxFilterEntries); err != nil {
		return err
	}
	if err := validateList("sensitive columns", c.SensitiveColumns, MaxSensitiveEntries); err != nil {
		return err
	}
	if err := ValidateScope(c.Scope); err != nil {
		return err
	}
	if err := normalizeSSL(c); err != nil {
		return err
	}
	return validateAuthAndSave(c)
}

func validateIdentity(c *Connection) error {
	if err := ValidateName(c.Name); err != nil {
		return err
	}
	switch c.Engine {
	case EnginePostgres, EngineMySQL:
	default:
		return invalid("engine must be postgres or mysql")
	}
	if err := ValidateHost(c.Host); err != nil {
		return err
	}
	if c.Port == 0 {
		c.Port = defaultPort(c.Engine)
	}
	if c.Port < 1 || c.Port > 65535 {
		return invalid("port must be between 1 and 65535")
	}
	if err := validateIdent("database", c.Database, false); err != nil {
		return err
	}
	return validateIdent("user", c.User, true)
}

func validateAuthAndSave(c *Connection) error {
	switch c.Auth {
	case AuthUserPassword, AuthNone:
	default:
		return invalid("auth must be user_password or none")
	}
	switch c.SaveMode {
	case SaveForever, SaveUntilRestart, SaveNever:
		return nil
	default:
		return invalid("save mode must be FOREVER, UNTIL_RESTART or NEVER")
	}
}

// normalizeSSL sets the default mode (require for a host that is not loopback)
// and checks the file paths. A disabled SSL keeps no file paths.
func normalizeSSL(c *Connection) error {
	s := &c.SSL
	switch s.Mode {
	case "":
		s.Mode = SSLRequire
		if isLoopbackHost(c.Host) {
			s.Mode = SSLDisable
		}
	case SSLDisable, SSLRequire, SSLVerifyCA, SSLVerifyFull:
	default:
		return invalid("ssl mode must be disable, require, verify-ca or verify-full")
	}
	if s.Mode == SSLDisable {
		*s = SSL{Mode: SSLDisable}
		return nil
	}
	for _, f := range []struct{ what, p string }{{"ssl ca path", s.CAPath}, {"ssl certificate path", s.CertPath}, {"ssl key path", s.KeyPath}} {
		if err := validatePath(f.what, f.p); err != nil {
			return err
		}
	}
	if (s.CertPath == "") != (s.KeyPath == "") {
		return invalid("a client certificate and a client key must be given together")
	}
	return nil
}
