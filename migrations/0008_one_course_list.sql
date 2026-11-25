-- Teams and Moodle courses share one list (AI-written): a team's prefs become a course's, and course ids carry
-- their source (`teams:{team}`, `moodle:{course}`). Teams come after the Moodle courses in the own order.

CREATE TABLE item_prefs_new (
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('channel', 'chat', 'course', 'book')),
    item TEXT NOT NULL,
    name TEXT,
    hidden INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1)),
    position INTEGER,
    PRIMARY KEY (user_id, kind, item)
) STRICT;

INSERT INTO item_prefs_new
SELECT user_id, kind, item, name, hidden, position FROM item_prefs WHERE kind IN ('channel', 'chat', 'book');

INSERT INTO item_prefs_new
SELECT user_id, 'course', 'moodle:' || item, name, hidden, position FROM item_prefs WHERE kind = 'course';

INSERT INTO item_prefs_new
SELECT t.user_id, 'course', 'teams:' || t.item, t.name, t.hidden,
       t.position + 1 + coalesce((SELECT max(c.position) FROM item_prefs c WHERE c.user_id = t.user_id AND c.kind = 'course'), -1)
FROM item_prefs t WHERE t.kind = 'team';

DROP TABLE item_prefs;
ALTER TABLE item_prefs_new RENAME TO item_prefs;
