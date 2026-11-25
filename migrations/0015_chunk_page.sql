-- The PDF page a chunk is on, from 1, so a hit opens there (AI-written).
ALTER TABLE chunks ADD COLUMN page INTEGER;
