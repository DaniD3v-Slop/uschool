-- Unified search (AI-written). `items` is what one user's sync found; `docs` and `chunks` hold file text by content,
-- shared by every item with the same content. A search reaches a doc only through an own item.

-- `hash`: SHA-256 of the file. A doc without chunks has no text that could be read.
CREATE TABLE docs (
    id INTEGER PRIMARY KEY,
    hash BLOB NOT NULL UNIQUE
) STRICT;

-- `at`: where the chunk starts, as shown to the reader (`line 12`).
CREATE TABLE chunks (
    doc_id INTEGER NOT NULL REFERENCES docs ON DELETE CASCADE,
    n INTEGER NOT NULL,
    at TEXT NOT NULL,
    text TEXT NOT NULL,
    UNIQUE (doc_id, n)
) STRICT;

CREATE VIRTUAL TABLE chunks_fts USING fts5(
    text, content = 'chunks', content_rowid = 'rowid', tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER chunks_insert AFTER INSERT ON chunks BEGIN
    INSERT INTO chunks_fts (rowid, text) VALUES (new.rowid, new.text);
END;

CREATE TRIGGER chunks_delete AFTER DELETE ON chunks BEGIN
    INSERT INTO chunks_fts (chunks_fts, rowid, text) VALUES ('delete', old.rowid, old.text);
END;

-- `ref`: a file id. `parent`: the course id, `place`: the course's own name upstream. `version` changes with the
-- content upstream. `doc_id` stays empty until the text is read, and a new version clears it.
CREATE TABLE items (
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    ref TEXT NOT NULL,
    kind TEXT NOT NULL,
    parent TEXT NOT NULL,
    place TEXT NOT NULL,
    title TEXT NOT NULL,
    mime TEXT NOT NULL,
    modified TEXT,
    version TEXT NOT NULL,
    size INTEGER,
    doc_id INTEGER REFERENCES docs,
    PRIMARY KEY (user_id, ref)
) STRICT;

CREATE INDEX items_doc ON items (doc_id);
CREATE INDEX items_ref ON items (ref, version);

CREATE VIRTUAL TABLE items_fts USING fts5(
    title, content = 'items', content_rowid = 'rowid', tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER items_insert AFTER INSERT ON items BEGIN
    INSERT INTO items_fts (rowid, title) VALUES (new.rowid, new.title);
END;

CREATE TRIGGER items_delete AFTER DELETE ON items BEGIN
    INSERT INTO items_fts (items_fts, rowid, title) VALUES ('delete', old.rowid, old.title);
END;

CREATE TRIGGER items_title AFTER UPDATE OF title ON items BEGIN
    INSERT INTO items_fts (items_fts, rowid, title) VALUES ('delete', old.rowid, old.title);
    INSERT INTO items_fts (rowid, title) VALUES (new.rowid, new.title);
END;

-- A doc goes with the last item that names it.
CREATE TRIGGER items_last_delete AFTER DELETE ON items
WHEN old.doc_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM items WHERE doc_id = old.doc_id) BEGIN
    DELETE FROM docs WHERE id = old.doc_id;
END;

CREATE TRIGGER items_last_update AFTER UPDATE OF doc_id ON items
WHEN old.doc_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM items WHERE doc_id = old.doc_id) BEGIN
    DELETE FROM docs WHERE id = old.doc_id;
END;

-- `source`: `teams:{team}` or `moodle:{course}`; `cursor`: Graph's delta link.
CREATE TABLE cursors (
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    source TEXT NOT NULL,
    cursor TEXT,
    synced_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, source)
) STRICT;
