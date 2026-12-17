-- Webinars: a public page where people sign up, then watch live (from a studio
-- session) or watch a video any time.
CREATE TABLE webinars (
    id               TEXT PRIMARY KEY,
    user_id          TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind             TEXT NOT NULL CHECK (kind IN ('LIVE', 'ON_DEMAND')),
    title            TEXT NOT NULL,
    description      TEXT NOT NULL DEFAULT '',
    -- Public address: /webinar/<slug>. Unrelated to the studio's join code,
    -- which viewers must never get.
    slug             TEXT NOT NULL UNIQUE,
    -- LIVE only: the studio session it's made in, and when.
    space_id         TEXT UNIQUE REFERENCES spaces(id) ON DELETE SET NULL,
    starts_at        TIMESTAMPTZ,
    duration_minutes INT NOT NULL DEFAULT 60,
    layout           TEXT NOT NULL DEFAULT 'speaker',
    live_at          TIMESTAMPTZ,
    ended_at         TIMESTAMPTZ,
    cancelled_at     TIMESTAMPTZ,
    -- The video to watch any time (for LIVE: the replay): an uploaded file, or
    -- one of the studio's finished recordings.
    video_key        TEXT,
    video_output_id  TEXT REFERENCES final_outputs(id) ON DELETE SET NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX webinars_user_idx ON webinars(user_id, created_at);

CREATE TABLE webinar_registrations (
    id              TEXT PRIMARY KEY,
    webinar_id      TEXT NOT NULL REFERENCES webinars(id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    email           TEXT NOT NULL,
    -- In the person's own watch link. Kept readable because reminders repeat
    -- the link; it only lets someone watch, which anyone can sign up for.
    token           TEXT NOT NULL UNIQUE,
    -- When they first watched, and last told us they still are.
    joined_at       TIMESTAMPTZ,
    last_seen_at    TIMESTAMPTZ,
    -- The next email to send them, if any.
    email_due       TEXT DEFAULT 'CONFIRM'
                    CHECK (email_due IN ('CONFIRM', 'MOVED', 'REMIND', 'CANCELLED')),
    email_after     TIMESTAMPTZ NOT NULL DEFAULT now(),
    email_tries     INT NOT NULL DEFAULT 0,
    emailed_at      TIMESTAMPTZ,
    reminder_queued BOOLEAN NOT NULL DEFAULT FALSE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (webinar_id, email)
);
-- What the email loop looks for.
CREATE INDEX webinar_registrations_email_idx ON webinar_registrations(email_after)
    WHERE email_due IS NOT NULL;
