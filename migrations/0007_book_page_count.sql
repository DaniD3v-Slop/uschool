-- The page count next to the pages JSON (AI-written): the shelf and every page request read it, and parsing the
-- JSON for it cost more than the rest of the shelf.
ALTER TABLE books ADD COLUMN page_count INTEGER NOT NULL DEFAULT 0;

UPDATE books SET page_count = json_array_length(pages);

CREATE TRIGGER books_page_count AFTER UPDATE OF pages ON books BEGIN
    UPDATE books SET page_count = json_array_length(new.pages) WHERE user_id = new.user_id AND id = new.id;
END;
