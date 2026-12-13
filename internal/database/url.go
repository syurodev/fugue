package database

import (
	"net/url"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// ParsedURL is the result of ParseURL. Connection holds the fields the URL
// carried and never the password. PendingID names the password the host kept
// in memory for the Save or Test that follows.
type ParsedURL struct {
	Connection      Connection
	PasswordPresent bool
	PendingID       string
}

func badURL() error {
	// Never the input: a URL may hold the password.
	return errcode.New(errcode.DatabaseInvalidURL, "the connection URL is not valid")
}

// parsedFields is a URL read without its password.
type parsedFields struct {
	conn     Connection
	password string
}

// ParseURL reads a connection URL on the host so a password never needs a round
// trip through a client (database.mdx §4). It accepts postgres://,
// postgresql://, mysql://, mariadb:// and the jdbc: forms of those, with query
// parameters such as sslmode. The password moves into memory under a pending id;
// no error and no field ever holds it.
func (s *Service) ParseURL(raw string) (ParsedURL, error) {
	f, err := parseURL(raw)
	if err != nil {
		return ParsedURL{}, err
	}
	out := ParsedURL{Connection: f.conn}
	if f.password == "" {
		return out, nil
	}
	pw := []byte(f.password)
	defer clear(pw)
	if len(pw) > MaxSecretBytes {
		return ParsedURL{}, badURL()
	}
	snap, err := s.requireUnlocked()
	if err != nil {
		return ParsedURL{}, err
	}
	id, err := s.keepPending(pw, f.conn.Host, f.conn.Port, f.conn.SSL.Mode)
	if err != nil {
		return ParsedURL{}, err
	}
	// A lock since the check must not leave the password behind.
	if s.vault.Snapshot() != snap {
		s.dropPending(id)
		return ParsedURL{}, errcode.New(errcode.FailedPrecondition, "vault is locked")
	}
	out.PasswordPresent, out.PendingID = true, id
	return out, nil
}

// parseURL does the parsing; it touches no state.
func parseURL(raw string) (parsedFields, error) {
	if len(raw) == 0 || len(raw) > MaxURLBytes {
		return parsedFields{}, badURL()
	}
	rest := raw
	if len(rest) >= 5 && strings.EqualFold(rest[:5], "jdbc:") {
		rest = rest[5:]
	}
	u, err := url.Parse(rest)
	if err != nil || u.Host == "" {
		return parsedFields{}, badURL()
	}
	engine, ok := engineOfScheme(u.Scheme)
	if !ok {
		return parsedFields{}, badURL()
	}
	f := parsedFields{conn: Connection{Engine: engine, Host: u.Hostname(), Database: strings.TrimPrefix(u.Path, "/")}}
	if ValidateHost(f.conn.Host) != nil || strings.Contains(f.conn.Database, "/") {
		return parsedFields{}, badURL()
	}
	if f.conn.Port, ok = portOf(u, engine); !ok {
		return parsedFields{}, badURL()
	}
	if u.User != nil {
		f.conn.User = u.User.Username()
		f.password, _ = u.User.Password()
	}
	applyQuery(&f, u.Query())
	return f, nil
}

// portOf reads the port of a URL, or the engine's default.
func portOf(u *url.URL, engine Engine) (int, bool) {
	p := u.Port()
	if p == "" {
		return defaultPort(engine), true
	}
	n, err := strconv.Atoi(p)
	return n, err == nil && n >= 1 && n <= 65535
}

func engineOfScheme(scheme string) (Engine, bool) {
	switch strings.ToLower(scheme) {
	case "postgres", "postgresql":
		return EnginePostgres, true
	case "mysql", "mariadb":
		return EngineMySQL, true
	default:
		return "", false
	}
}

// applyQuery reads the parameters Fugue understands: sslmode and friends, and
// the user and password JDBC puts in the query. Unknown parameters are ignored.
func applyQuery(f *parsedFields, q url.Values) {
	if v := q.Get("user"); v != "" && f.conn.User == "" {
		f.conn.User = v
	}
	if v := q.Get("password"); v != "" && f.password == "" {
		f.password = v
	}
	f.conn.SSL.CAPath = firstNonEmpty(q.Get("sslrootcert"), q.Get("sslCA"))
	f.conn.SSL.CertPath = firstNonEmpty(q.Get("sslcert"), q.Get("sslCert"))
	f.conn.SSL.KeyPath = firstNonEmpty(q.Get("sslkey"), q.Get("sslKey"))
	mode := firstNonEmpty(q.Get("sslmode"), q.Get("ssl-mode"), q.Get("sslMode"))
	switch {
	case mode != "":
		f.conn.SSL.Mode = sslModeOf(mode)
	case strings.EqualFold(q.Get("useSSL"), "false") || strings.EqualFold(q.Get("ssl"), "false"):
		f.conn.SSL.Mode = SSLDisable
	case strings.EqualFold(q.Get("useSSL"), "true") || strings.EqualFold(q.Get("ssl"), "true"):
		f.conn.SSL.Mode = SSLRequire
	}
}

func firstNonEmpty(vals ...string) string {
	for _, v := range vals {
		if v != "" {
			return v
		}
	}
	return ""
}

// sslModeOf maps the spellings of libpq and of MySQL to Fugue's four modes. The
// "try, then fall back" modes of libpq (allow, prefer) and MySQL's PREFERRED map
// to require: Fugue never silently falls back to plaintext. A value it does not
// know maps to require as well, never to a weaker mode.
func sslModeOf(v string) SSLMode {
	switch strings.ToLower(v) {
	case "disable", "disabled":
		return SSLDisable
	case "verify-ca", "verify_ca":
		return SSLVerifyCA
	case "verify-full", "verify_identity", "verify-identity":
		return SSLVerifyFull
	default:
		return SSLRequire
	}
}
