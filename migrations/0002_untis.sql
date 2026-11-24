-- WebUntis absences per user (AI-written): the last raw pull, sync state, own reasons per day, subject groups.

-- `raw` is the pull as WebUntis sent it, so model fixes apply without a new pull; `fetched_at` is its time.
-- `blocked_login` is the hash of a login WebUntis rejected: nothing logs in with it again.
CREATE TABLE untis_sync (
    user_id INTEGER PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    raw TEXT CHECK (raw IS NULL OR json_valid(raw)),
    fetched_at TEXT,
    last_sync TEXT,
    last_error TEXT,
    last_attempt INTEGER,
    blocked_login TEXT
) STRICT;

-- `exported_at`: when the day went into a letter; `asked_at`: when the assistant asked for its reason.
CREATE TABLE absence_notes (
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    date TEXT NOT NULL,
    reason TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL,
    exported_at TEXT,
    asked_at TEXT,
    PRIMARY KEY (user_id, date)
) STRICT;

-- Subjects counted as one in the attendance view (BWM = BWM1 + BWM2); a subject is in at most one group.
CREATE TABLE subject_groups (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    name TEXT NOT NULL,
    subjects TEXT NOT NULL CHECK (json_valid(subjects)),
    UNIQUE (user_id, name)
) STRICT;
