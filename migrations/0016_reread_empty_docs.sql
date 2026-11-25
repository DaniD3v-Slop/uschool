-- Office files from Teams came as PDF but went to the extractor as Office files, which it couldn't read: every file
-- stored without text is read once more (AI-written).
UPDATE items SET doc_id = NULL WHERE doc_id IN (SELECT id FROM docs WHERE id NOT IN (SELECT doc_id FROM chunks));
DELETE FROM docs WHERE id NOT IN (SELECT doc_id FROM chunks);
