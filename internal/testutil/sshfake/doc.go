// Package sshfake is an SSH server in x/crypto's server mode on loopback, for
// tests of the SSH tunnel and of every module that tunnels through it. It
// records what the client asked for and has switches to refuse, stall, drop and
// hang. Moved out of the sshconn tests so the Database module's tests can tunnel
// through the real sshconn Forward.
//
// Owner: quality gates (docs/quality-gates.md section 6). Allowed callers: test
// files only; the arch tests reject production imports.
package sshfake
