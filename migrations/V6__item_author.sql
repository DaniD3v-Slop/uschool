-- Who put a file up (AI-written), as Teams or Moodle names them; null where they don't say. Teams libraries are listed
-- once more in full, so the files found before get theirs.
ALTER TABLE items ADD COLUMN author text;

UPDATE cursors SET cursor = NULL WHERE source LIKE 'teams:%';
