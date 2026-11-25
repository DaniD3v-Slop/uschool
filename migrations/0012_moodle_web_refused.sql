-- The key of a login the Moodle website refused (AI-written), kept across restarts so it isn't tried there again
-- until the user saves the login again.
ALTER TABLE moodle_state ADD COLUMN web_refused TEXT;
