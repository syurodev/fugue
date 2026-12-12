// Package sshconn owns the reusable SSH configurations (ssh.mdx, H-62): their
// model and validation, the sealed store behind them (ssh_configs), the
// passphrase and password handling by save mode, and the read-only importer of
// ~/.ssh/config. It never runs a command from the user's SSH files and never
// returns a secret.
//
// Owner: SSH configurations (FUG-285). Allowed callers: internal/app, which
// composes the store behind the Host API and supplies the secret store port,
// and this package's tests.
package sshconn
