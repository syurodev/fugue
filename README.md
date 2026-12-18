# Fugue

Fugue by SynX is a local-first, all-in-one Go core. One host process (`fugue serve`) owns the
data directory, the vault, the execution store and every service. The desktop shell and other
clients talk to it only through the versioned Host API.

The current goal is stage A: drive the first-party agent CLIs (Claude Code, Codex, Antigravity)
under the user's own logins, show them in the Electron desktop app (`desktop/`), and let agents on different
vendors work as a team. The native agent harness follows in stage B.

- Work board and status: [Fugue team in Linear](https://linear.app/fugue) (`FUG-*`)
- Release verification evidence: [docs/verification.md](docs/verification.md)
- Quality rules and how they are enforced: [docs/quality-gates.md](docs/quality-gates.md)
- Rules for agents working in this repository: [AGENTS.md](AGENTS.md)

## Run from source

```sh
task build                                           # build the host into bin/fugue
task run:gpui                                        # build and start the GPUI client (desktop-gpui/)
```

The Electron client in `desktop/` is frozen (FUG-407): no CI job builds it and it is kept only as a
behaviour reference. Its `desktop:*` tasks and `task run` still work for reading it
(`task desktop:install` once, then `task run`); do not extend it.

The host (`fugue serve`) uses your real data directory and your real vendor logins unless
`SYNX_FUGUE_DATA_DIR` points at a scratch directory.

If a host from an older build is still running, the app connects to it; it exits about a minute
after the last window closes, or stop it with `pkill -f "bin/fugue serve"`.

## License

Apache License 2.0. See [LICENSE](LICENSE).
