-- The SHA-256 of a chunk's or book page's text, its key in the vector store; the server fills it in.
ALTER TABLE chunks ADD COLUMN hash BLOB;
ALTER TABLE book_pages ADD COLUMN hash BLOB;
CREATE INDEX chunks_hash ON chunks (hash);
CREATE INDEX book_pages_hash ON book_pages (hash);
