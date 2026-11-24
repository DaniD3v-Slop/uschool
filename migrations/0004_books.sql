-- digi4school books each user downloaded (AI-written). The page files live in DATA_DIR/books/<user>/<book>/; these
-- rows hold what the website shows about them and the text of every page for search.
CREATE TABLE books (
    user_id INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    id INTEGER NOT NULL,
    code TEXT NOT NULL,
    title TEXT NOT NULL,
    publisher TEXT NOT NULL,
    -- loading, text (text indexed, pages still loading), ready or error.
    state TEXT NOT NULL,
    error TEXT,
    -- The placement version the text was put on the pages with; an older one downloads the book again.
    place INTEGER NOT NULL DEFAULT 0,
    -- JSON: [{label, w, h}] and [{title, page}].
    pages TEXT NOT NULL DEFAULT '[]',
    toc TEXT NOT NULL DEFAULT '[]',
    has_text INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, id)
) STRICT;

CREATE TABLE book_pages (
    user_id INTEGER NOT NULL,
    book_id INTEGER NOT NULL,
    n INTEGER NOT NULL,
    label TEXT NOT NULL,
    -- JSON: [[x, top, width, height, text]] in the page's SVG coordinates.
    runs TEXT NOT NULL,
    text TEXT NOT NULL,
    UNIQUE (user_id, book_id, n),
    FOREIGN KEY (user_id, book_id) REFERENCES books ON DELETE CASCADE
) STRICT;

CREATE VIRTUAL TABLE book_pages_fts USING fts5(
    text, content = 'book_pages', content_rowid = 'rowid', tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER book_pages_insert AFTER INSERT ON book_pages BEGIN
    INSERT INTO book_pages_fts (rowid, text) VALUES (new.rowid, new.text);
END;

CREATE TRIGGER book_pages_delete AFTER DELETE ON book_pages BEGIN
    INSERT INTO book_pages_fts (book_pages_fts, rowid, text) VALUES ('delete', old.rowid, old.text);
END;
