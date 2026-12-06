-- What the school services last answered, per user (AI-written); `key` starts with the service, e.g. `microsoft:chats`.
CREATE TABLE cache (
    user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    key text NOT NULL,
    value jsonb NOT NULL,
    fetched timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, key)
);
