-- Moodle web service tokens per user (AI-written). `token_key` and `blocked_login` hash the site, user and password:
-- a token belongs to that login, and a login Moodle rejected never logs in again until the user changes it.
CREATE TABLE moodle_state (
    user_id INTEGER PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    token_key TEXT,
    token TEXT,
    blocked_login TEXT
) STRICT;
