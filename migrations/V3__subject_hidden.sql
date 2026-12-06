-- A hidden subject (AI-written) stays out of the subject list, menus and colors, but keeps its codes, courses and
-- books, so they are not suggested again.
ALTER TABLE subjects ADD COLUMN hidden boolean NOT NULL DEFAULT false;
