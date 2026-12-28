-- FUG-685: the pull requests a vendor session created, by repository and number. The address is
-- derived from them (github.com only). A title is never written to disk. `state`, `additions`
-- and `deletions` are what `gh` last said, so a row can be shown without it.
CREATE TABLE vendor_session_pulls (
    session_id TEXT NOT NULL REFERENCES vendor_sessions(session_id) ON DELETE CASCADE,
    repo       TEXT NOT NULL COLLATE NOCASE CHECK (length(CAST(repo AS BLOB)) BETWEEN 3 AND 140 AND instr(repo, '/') > 1),
    number     INTEGER NOT NULL CHECK (number BETWEEN 1 AND 2147483647),
    state      TEXT NOT NULL DEFAULT '' CHECK (state IN ('', 'open', 'draft', 'merged', 'closed')),
    additions  INTEGER NOT NULL DEFAULT 0 CHECK (additions >= 0),
    deletions  INTEGER NOT NULL DEFAULT 0 CHECK (deletions >= 0),
    linked_at  TEXT NOT NULL,
    -- Linked because the session's own call created it, not only because its branch is the head.
    by_call    INTEGER NOT NULL DEFAULT 0 CHECK (by_call IN (0, 1)),
    PRIMARY KEY (session_id, repo, number)
);
CREATE INDEX idx_vendor_session_pulls_request ON vendor_session_pulls (repo, number);
-- Requests a call of the session may have created: none is a link, counted or shown until `gh`
-- says it was created while the call ran.
CREATE TABLE vendor_session_pull_candidates (
    session_id TEXT NOT NULL REFERENCES vendor_sessions(session_id) ON DELETE CASCADE,
    repo       TEXT NOT NULL COLLATE NOCASE CHECK (length(CAST(repo AS BLOB)) BETWEEN 3 AND 140 AND instr(repo, '/') > 1),
    number     INTEGER NOT NULL CHECK (number BETWEEN 1 AND 2147483647),
    started_at TEXT NOT NULL,
    ended_at   TEXT NOT NULL,
    -- The order of the last asks, over all sessions: 0 while never asked about.
    tried      INTEGER NOT NULL DEFAULT 0 CHECK (tried >= 0),
    -- The asks `gh` answered that it could not resolve the repository.
    unresolved INTEGER NOT NULL DEFAULT 0 CHECK (unresolved >= 0),
    PRIMARY KEY (session_id, repo, number)
);
-- The sessions whose stored transcript was looked through for them.
CREATE TABLE vendor_session_pull_scans (
    session_id TEXT PRIMARY KEY REFERENCES vendor_sessions(session_id) ON DELETE CASCADE,
    scanned_at TEXT NOT NULL
);
