-- Users, app sessions, service logins and team prefs (AI-written). Every row below `users` belongs to one user.

CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    issuer TEXT NOT NULL,
    subject TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (issuer, subject)
) STRICT;

-- `token_hash` is the SHA-256 of the cookie value; the value itself is never stored.
CREATE TABLE sessions (
    token_hash BLOB PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
) STRICT;

-- OIDC logins between the redirect to the IdP and its callback.
CREATE TABLE oidc_logins (
    state TEXT PRIMARY KEY,
    nonce TEXT NOT NULL,
    verifier TEXT NOT NULL,
    redirect TEXT NOT NULL,
    expires_at INTEGER NOT NULL
) STRICT;

CREATE TABLE mcp_tokens (
    token_hash BLOB PRIMARY KEY,
    user_id INTEGER NOT NULL UNIQUE REFERENCES users ON DELETE CASCADE
) STRICT;

-- The stored login of one service, as that service's JSON.
CREATE TABLE logins (
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    service TEXT NOT NULL CHECK (service IN ('microsoft', 'untis', 'moodle', 'digi4school')),
    data TEXT NOT NULL CHECK (json_valid(data)),
    PRIMARY KEY (user_id, service)
) STRICT;

-- Own display names and hidden flags for teams and channels; Microsoft never sees them.
CREATE TABLE team_prefs (
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    item TEXT NOT NULL,
    name TEXT,
    hidden INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1)),
    PRIMARY KEY (user_id, item)
) STRICT;
