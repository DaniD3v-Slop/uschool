-- MCP clients sign in through OAuth (AI-written); the hand-made bearer tokens go.

DROP TABLE mcp_tokens;

-- Clients from dynamic registration; clients with a metadata document URL aren't stored.
CREATE TABLE oauth_clients (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    redirect_uris TEXT NOT NULL CHECK (json_valid(redirect_uris)),
    used_at INTEGER NOT NULL
) STRICT;

-- One consent of a user to a client. Tokens are stored as SHA-256 hashes; `previous_hash` is the refresh token
-- before the last rotation, so its reuse ends the grant.
CREATE TABLE oauth_grants (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    client_id TEXT NOT NULL,
    client_name TEXT NOT NULL,
    scopes TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    used_at INTEGER NOT NULL,
    access_hash BLOB NOT NULL UNIQUE,
    access_expires INTEGER NOT NULL,
    refresh_hash BLOB NOT NULL UNIQUE,
    previous_hash BLOB UNIQUE,
    refresh_expires INTEGER NOT NULL
) STRICT;

CREATE INDEX oauth_grants_user ON oauth_grants (user_id);
