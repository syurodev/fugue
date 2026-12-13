// Package database owns the Database module's engine (database.mdx, H-59): the
// connection store (database_connections), the password handling by save mode,
// the PostgreSQL and MySQL/MariaDB drivers behind one Driver interface, the
// connection URL parser, the pool manager and the step-by-step connection test.
// It never returns a password, a DSN or text a server sent without cleaning it
// first (DB-20).
//
// Owner: Database module (FUG-288). Allowed callers: internal/app, which
// composes the store behind the Host API and supplies the secret store and
// tunnel ports, and this package's tests.
package database
