-- FUG-725: which signed-in account of a code host sees the pull requests of an owner, or of the
-- repository a root stands in, so that a start or an unlock does not search again. A login is a
-- hint and is checked again when it is read; no token is kept. `provider` is the kind of code
-- host: 'github', others later.
CREATE TABLE vendor_pull_accounts (
    provider    TEXT NOT NULL CHECK (length(CAST(provider AS BLOB)) BETWEEN 1 AND 32),
    host        TEXT NOT NULL COLLATE NOCASE CHECK (length(CAST(host AS BLOB)) BETWEEN 1 AND 253),
    -- One of the two is asked about: an owner in any case, or a root's path as it is.
    owner       TEXT NOT NULL DEFAULT '' COLLATE NOCASE CHECK (length(CAST(owner AS BLOB)) <= 140),
    root        TEXT NOT NULL DEFAULT '' CHECK (length(CAST(root AS BLOB)) <= 4096),
    login       TEXT NOT NULL CHECK (length(CAST(login AS BLOB)) BETWEEN 1 AND 255),
    answered_at TEXT NOT NULL,
    CHECK ((owner = '') <> (root = '')),
    PRIMARY KEY (provider, host, owner, root)
);
