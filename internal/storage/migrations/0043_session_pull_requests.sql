-- FUG-685: the pull requests a vendor session created, by repository and number. The address is
-- derived from them (github.com only). A title is never written to disk. `state`, `additions`
-- and `deletions` are what `gh` last said, so a row can be shown without it.
CREATE TABLE vendor_session_pulls (
    session_id TEXT NOT NULL REFERENCES vendor_sessions(session_id) ON DELETE CASCADE,
    repo       TEXT NOT NULL CHECK (length(CAST(repo AS BLOB)) BETWEEN 3 AND 140 AND instr(repo, '/') > 1),
    number     INTEGER NOT NULL CHECK (number BETWEEN 1 AND 2147483647),
    state      TEXT NOT NULL DEFAULT '' CHECK (state IN ('', 'open', 'draft', 'merged', 'closed')),
    additions  INTEGER NOT NULL DEFAULT 0 CHECK (additions >= 0),
    deletions  INTEGER NOT NULL DEFAULT 0 CHECK (deletions >= 0),
    linked_at  TEXT NOT NULL,
    PRIMARY KEY (session_id, repo, number)
);
CREATE INDEX idx_vendor_session_pulls_request ON vendor_session_pulls (repo, number);
-- The sessions whose stored transcript was looked through for them.
CREATE TABLE vendor_session_pull_scans (
    session_id TEXT PRIMARY KEY REFERENCES vendor_sessions(session_id) ON DELETE CASCADE,
    scanned_at TEXT NOT NULL
);
