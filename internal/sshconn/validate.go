package sshconn

import (
	"net/netip"
	"path/filepath"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func invalid(msg string) error { return errcode.New(errcode.SSHInvalidConfig, msg) }

// ValidateName checks a configuration name: 1..100 runes, printable, no
// leading or trailing space (SSH-16).
func ValidateName(name string) error {
	if name == "" || !utf8.ValidString(name) {
		return invalid("name must be valid UTF-8 and not empty")
	}
	if utf8.RuneCountInString(name) > MaxNameRunes {
		return invalid("name must be at most 100 characters")
	}
	for _, r := range name {
		if !unicode.IsPrint(r) {
			return invalid("name must contain printable characters only")
		}
	}
	if name != strings.TrimSpace(name) {
		return invalid("name must not start or end with a space")
	}
	return nil
}

// ValidateHost checks a host name or IP address. The allowlist keeps spaces,
// control characters and a leading "-" out, so a value that ever reaches a CLI
// cannot become an option (SSH-16).
func ValidateHost(host string) error {
	if host == "" || len(host) > MaxHostBytes {
		return invalid("host must be 1..253 characters")
	}
	if host[0] == '-' {
		return invalid("host must not start with '-'")
	}
	for i := range len(host) {
		if !isHostChar(host[i]) {
			return invalid("host may contain letters, digits and . - _ : only")
		}
	}
	if strings.Contains(host, ":") {
		if _, err := netip.ParseAddr(host); err != nil {
			return invalid("host with ':' must be an IPv6 address")
		}
	}
	return nil
}

// isHostChar is the host allowlist: ASCII letters and digits, ".", "-", "_"
// and ":" (for IPv6).
func isHostChar(c byte) bool {
	return c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '.' || c == '-' || c == '_' || c == ':'
}

// ValidateUser checks a user name with the character rule of host: no
// whitespace, control characters or leading "-" (SSH-16).
func ValidateUser(user string) error {
	if user == "" || len(user) > MaxUserBytes || !utf8.ValidString(user) {
		return invalid("user must be valid UTF-8 of 1..128 bytes")
	}
	if user[0] == '-' {
		return invalid("user must not start with '-'")
	}
	for _, r := range user {
		if unicode.IsSpace(r) || unicode.IsControl(r) || !unicode.IsPrint(r) {
			return invalid("user must not contain spaces or control characters")
		}
	}
	return nil
}

// ValidatePort checks 1..65535 (SSH-16).
func ValidatePort(port int) error {
	if port < 1 || port > 65535 {
		return invalid("port must be between 1 and 65535")
	}
	return nil
}

// ValidateKeyPath checks a key path: absolute, or starting with "~/". It is
// stored as typed and its content is never read here (SSH-02).
func ValidateKeyPath(p string) error {
	if p == "" || len(p) > MaxKeyPathBytes || !utf8.ValidString(p) {
		return invalid("key path must be valid UTF-8 of at most 4096 bytes")
	}
	if hasControlOrFormat(p) {
		return invalid("key path must not contain control or format characters")
	}
	if !strings.HasPrefix(p, "~/") && !filepath.IsAbs(p) {
		return invalid("key path must be absolute or start with ~/")
	}
	return nil
}

// ValidateScope checks a scope.
func ValidateScope(s Scope) error {
	switch s.Kind {
	case ScopeGlobal:
		if s.WorkspaceID != "" {
			return invalid("a global configuration has no workspace id")
		}
	case ScopeWorkspace:
		if s.WorkspaceID == "" || len(s.WorkspaceID) > MaxScopeIDBytes || !utf8.ValidString(s.WorkspaceID) {
			return invalid("a workspace configuration needs a workspace id of at most 128 bytes")
		}
		if hasControlOrFormat(s.WorkspaceID) {
			return invalid("workspace id must not contain control or format characters")
		}
	default:
		return invalid("scope must be global or workspace")
	}
	return nil
}

// normalize validates every field of c that the caller controls and sets the
// stored form: the default port, and no key path unless the auth is a key file.
func normalize(c *Config) error {
	if err := validateIdentity(c); err != nil {
		return err
	}
	if c.Port == 0 {
		c.Port = DefaultPort
	}
	if err := ValidatePort(c.Port); err != nil {
		return err
	}
	if err := ValidateScope(c.Scope); err != nil {
		return err
	}
	switch c.Auth {
	case AuthKeyFile:
		if err := ValidateKeyPath(c.KeyPath); err != nil {
			return err
		}
	case AuthAgent, AuthPassword:
		c.KeyPath = ""
	default:
		return invalid("auth must be KEY_FILE, AGENT or PASSWORD")
	}
	switch c.SaveMode {
	case SaveForever, SaveUntilRestart, SaveNever:
		return nil
	default:
		return invalid("save mode must be FOREVER, UNTIL_RESTART or NEVER")
	}
}

func validateIdentity(c *Config) error {
	if err := ValidateName(c.Name); err != nil {
		return err
	}
	if err := ValidateHost(c.Host); err != nil {
		return err
	}
	return ValidateUser(c.User)
}

// hasControlOrFormat reports a control character or a format character such
// as a bidi override.
func hasControlOrFormat(s string) bool {
	for _, r := range s {
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			return true
		}
	}
	return false
}
