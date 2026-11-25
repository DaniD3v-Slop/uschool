-- When a file that failed to download or extract is tried again, and whether its source refused it, so it's found by
-- name only until it changes (AI-written). Files stored without text after a failed extraction are read once more.
ALTER TABLE items ADD COLUMN tries INTEGER NOT NULL DEFAULT 0;
ALTER TABLE items ADD COLUMN retry_at INTEGER;
ALTER TABLE items ADD COLUMN refused INTEGER NOT NULL DEFAULT 0;
UPDATE items SET doc_id = NULL WHERE doc_id IN (SELECT id FROM docs WHERE id NOT IN (SELECT doc_id FROM chunks));
DELETE FROM docs WHERE id NOT IN (SELECT doc_id FROM chunks);
