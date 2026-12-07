-- What the website remembers per user (AI-written), such as the menu order or a book's last page, so no browser keeps
-- it. Each value is small JSON the website alone reads.
CREATE TABLE settings (
    user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    key text NOT NULL,
    value jsonb NOT NULL,
    PRIMARY KEY (user_id, key)
);
