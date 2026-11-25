-- Who is signed in, and each session's device, last use and ID token (AI-written).

ALTER TABLE users ADD COLUMN name TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN email TEXT NOT NULL DEFAULT '';

-- `id` is what the user sees of a session; ids are never reused. `id_token` is the IdP's ID token of the login, sent
-- back as the hint when signing out there.
CREATE TABLE sessions_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    token_hash BLOB NOT NULL UNIQUE,
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    used_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    device TEXT NOT NULL,
    id_token TEXT
) STRICT;
INSERT INTO sessions_new (token_hash, user_id, created_at, used_at, expires_at, device)
    SELECT token_hash, user_id, unixepoch(), unixepoch(), expires_at, '' FROM sessions;
DROP TABLE sessions;
ALTER TABLE sessions_new RENAME TO sessions;
CREATE INDEX sessions_user ON sessions (user_id);
