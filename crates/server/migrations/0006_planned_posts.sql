-- Social posts planned on the calendar. CasaTune doesn't publish them: it
-- emails the owner when it's time, and they mark the post as posted.
CREATE TABLE planned_posts (
    id              TEXT PRIMARY KEY,
    user_id         TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    title           TEXT NOT NULL,
    caption         TEXT NOT NULL DEFAULT '',
    platforms       TEXT[] NOT NULL DEFAULT '{}',
    post_at         TIMESTAMPTZ NOT NULL,
    posted_at       TIMESTAMPTZ,
    -- Set once the reminder email went out; cleared when post_at changes.
    reminded_at     TIMESTAMPTZ,
    reminder_tries  INT NOT NULL DEFAULT 0,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX planned_posts_user_idx ON planned_posts(user_id, post_at);
-- What the reminder loop looks for every minute.
CREATE INDEX planned_posts_due_idx ON planned_posts(post_at)
    WHERE posted_at IS NULL AND reminded_at IS NULL;
