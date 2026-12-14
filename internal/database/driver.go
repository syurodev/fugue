package database

import (
	"context"
	"crypto/tls"
	"net"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// DialFunc opens the network connection to the database: straight to the host,
// or to the loopback end of an SSH tunnel. The driver never dials anything
// else, so a hostname in the driver's own configuration is never resolved.
type DialFunc func(ctx context.Context) (net.Conn, error)

// Spec is everything a driver needs to open a pool. It is built per attempt and
// never stored; the owner zeroes Password when the pool closes.
type Spec struct {
	Dial     DialFunc
	User     string
	Password []byte
	Database string
	// TLS is nil for SSL disabled. For every other mode it carries the
	// verification the mode asks for and, for verify-full, the real host as
	// ServerName even when Dial goes through a tunnel.
	TLS *tls.Config
	// DirectLoopback says the connection is direct (no SSH tunnel) to a loopback
	// host. Only then may MySQL fetch the server's RSA key without TLS.
	DirectLoopback bool
	// ReadOnly makes every transaction of the pool read-only at the server
	// (PostgreSQL default_transaction_read_only): the pools of other databases of
	// a connection only browse (FUG-316).
	ReadOnly bool
}

// Info is what a server reports about itself.
type Info struct {
	Version string
}

// Handle is one open pool of a driver.
type Handle interface {
	// Ping runs SELECT 1 and reads the server version.
	Ping(ctx context.Context) (Info, error)
	// ListDatabases lists the databases the user can connect to.
	ListDatabases(ctx context.Context) ([]string, error)
	// OpenConn opens a dedicated connection for a session, outside the pool's
	// limits: the host bounds sessions itself (DB-11).
	OpenConn(ctx context.Context) (Conn, error)
	// Close closes the pool and every connection in it.
	Close()
}

// Driver opens pools for one engine (DB-02). There are two implementations,
// PostgreSQL on pgx and MySQL on go-sql-driver/mysql.
type Driver interface {
	// Open builds the pool and proves it by connecting once; a failure is a
	// coded error whose text holds neither the password nor the user.
	Open(ctx context.Context, spec *Spec) (Handle, error)
}

// queryRow runs one query that returns one value and scans it into dest.
type queryRow func(ctx context.Context, query string, dest any) error

// ping is the Ping both drivers share: SELECT 1, then the version query. A
// failure is classified by the driver's own classify.
func ping(ctx context.Context, spec *Spec, q queryRow, versionQuery string, classify func(error, *Spec) *ConnectError) (Info, error) {
	var one int
	if err := q(ctx, "SELECT 1", &one); err != nil {
		return Info{}, classify(err, spec)
	}
	if one != 1 {
		return Info{}, newConnectError(errcode.DatabaseUnreachable, "", spec)
	}
	var version string
	if err := q(ctx, versionQuery, &version); err != nil {
		return Info{}, classify(err, spec)
	}
	return Info{Version: cleanVersion(version)}, nil
}

// Limits on what a server may list: it is untrusted and could send millions of
// names or one huge one.
const (
	// MaxDatabaseNames is the most database names ListDatabases returns.
	MaxDatabaseNames = 10000
	// MaxDatabaseNameBytes is the longest database name returned; longer names
	// are cut.
	MaxDatabaseNameBytes = 256
)

// nameList collects the names of a listing under the limits above.
type nameList struct{ names []string }

// add cleans and keeps a name; false means the list is full and the caller stops
// reading.
func (l *nameList) add(name string) bool {
	if len(l.names) >= MaxDatabaseNames {
		return false
	}
	name = cleanName(name)
	if len(name) > MaxDatabaseNameBytes {
		cut := MaxDatabaseNameBytes
		for cut > 0 && !utf8.RuneStart(name[cut]) {
			cut--
		}
		name = name[:cut]
	}
	l.names = append(l.names, name)
	return true
}
