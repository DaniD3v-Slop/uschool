-- People take own names and hidden flags too (AI-written): kind `person`, by directory user id.

CREATE TABLE item_prefs_new (
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('channel', 'chat', 'course', 'book', 'person')),
    item TEXT NOT NULL,
    name TEXT,
    hidden INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1)),
    position INTEGER,
    PRIMARY KEY (user_id, kind, item)
) STRICT;

INSERT INTO item_prefs_new SELECT user_id, kind, item, name, hidden, position FROM item_prefs;

DROP TABLE item_prefs;
ALTER TABLE item_prefs_new RENAME TO item_prefs;
