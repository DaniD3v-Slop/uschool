-- Teachers (AI-written), per user since each user sees their own school: the WebUntis code, the full name WebUntis
-- shows and the school account with exactly that name. `checked` is when the directory was last asked.
CREATE TABLE teachers (
    user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    code text NOT NULL,
    name text NOT NULL,
    person text,
    address text,
    checked timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, code)
);
