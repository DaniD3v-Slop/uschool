-- Own names, hidden flags and own order for every list the website shows (AI-written); replaces team_prefs.
-- `position` orders one list: items with one come first, the rest keep the service's order.

CREATE TABLE item_prefs (
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('team', 'channel', 'chat', 'course', 'book')),
    item TEXT NOT NULL,
    name TEXT,
    hidden INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1)),
    position INTEGER,
    PRIMARY KEY (user_id, kind, item)
) STRICT;

-- Channel ids are 19:...@thread.tacv2, team ids GUIDs.
INSERT INTO item_prefs (user_id, kind, item, name, hidden)
SELECT user_id, iif(item LIKE '19:%', 'channel', 'team'), item, name, hidden FROM team_prefs;

DROP TABLE team_prefs;
