-- CasaTune initial schema.
--
-- Status-like columns are TEXT with CHECK constraints (not Postgres enums) so
-- adding a value later is a one-line migration. IDs are text (UUIDv7) so they
-- sort by creation time and stay opaque to the web client.

-- ── People & sign-in ──────────────────────────────────────────────────────

CREATE TABLE users (
    id                  TEXT PRIMARY KEY,
    -- "google" | "microsoft"; together with sso_subject identifies the login.
    sso_provider        TEXT NOT NULL,
    sso_subject         TEXT NOT NULL,
    name                TEXT NOT NULL,
    email               TEXT NOT NULL UNIQUE,
    avatar              TEXT,
    avatar_key          TEXT,
    is_admin            BOOLEAN NOT NULL DEFAULT FALSE,
    -- Once edited in-app, SSO sign-ins stop overwriting name/avatar.
    profile_customized  BOOLEAN NOT NULL DEFAULT FALSE,
    cloud_backup_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    target_fps          INT NOT NULL DEFAULT 30,
    video_resolution    INT NOT NULL DEFAULT 2160,
    audio_sample_rate   INT NOT NULL DEFAULT 48000,
    noise_suppression   BOOLEAN NOT NULL DEFAULT FALSE,
    auto_gain_control   BOOLEAN NOT NULL DEFAULT FALSE,
    echo_cancellation   BOOLEAN NOT NULL DEFAULT FALSE,
    recording_mode      TEXT NOT NULL DEFAULT 'VIDEO_AND_AUDIO'
                        CHECK (recording_mode IN ('VIDEO_AND_AUDIO', 'AUDIO_ONLY')),
    onboarded_at        TIMESTAMPTZ,
    onboarding          JSONB,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (sso_provider, sso_subject)
);

-- Signed-in sessions. Only a SHA-256 of the token is stored, so a database
-- leak can't be replayed as logins. Web uses it as a cookie, desktop as a
-- bearer token.
CREATE TABLE auth_sessions (
    token_hash   TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    client       TEXT NOT NULL CHECK (client IN ('web', 'desktop')),
    user_agent   TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at   TIMESTAMPTZ NOT NULL
);
CREATE INDEX auth_sessions_user_idx ON auth_sessions(user_id);

-- In-flight SSO logins: CSRF state → nonce + PKCE verifier. Short-lived.
CREATE TABLE sso_login_states (
    state         TEXT PRIMARY KEY,
    provider      TEXT NOT NULL,
    nonce         TEXT NOT NULL,
    pkce_verifier TEXT NOT NULL,
    client        TEXT NOT NULL CHECK (client IN ('web', 'desktop')),
    return_to     TEXT,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Desktop sign-in: the browser leg ends with a one-time code handed to the
-- app through a casatune:// deep link, swapped for a session token once.
CREATE TABLE desktop_login_codes (
    code_hash  TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);

-- ── Spaces (studios / calls) ──────────────────────────────────────────────

CREATE TABLE spaces (
    id                TEXT PRIMARY KEY,
    host_id           TEXT NOT NULL REFERENCES users(id),
    title             TEXT NOT NULL,
    description       TEXT,
    join_code         TEXT NOT NULL UNIQUE,
    livekit_room_name TEXT UNIQUE,
    status            TEXT NOT NULL DEFAULT 'LIVE'
                      CHECK (status IN ('SCHEDULED', 'LIVE', 'ENDED', 'PROCESSING', 'READY')),
    recording_status  TEXT NOT NULL DEFAULT 'IDLE'
                      CHECK (recording_status IN ('IDLE', 'RECORDING', 'STOPPED')),
    scheduled_for     TIMESTAMPTZ,
    invitees          TEXT[] NOT NULL DEFAULT '{}',
    start_time        TIMESTAMPTZ,
    end_time          TIMESTAMPTZ,
    expires_at        TIMESTAMPTZ,
    ended_reason      TEXT,
    duration          BIGINT,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX spaces_host_created_idx ON spaces(host_id, created_at);

CREATE TABLE space_participants (
    id                     TEXT PRIMARY KEY,
    space_id               TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    user_id                TEXT REFERENCES users(id),
    participant_session_id TEXT NOT NULL,
    livekit_identity       TEXT UNIQUE,
    display_name           TEXT,
    is_guest               BOOLEAN NOT NULL DEFAULT FALSE,
    is_active              BOOLEAN NOT NULL DEFAULT TRUE,
    role                   TEXT NOT NULL DEFAULT 'GUEST'
                           CHECK (role IN ('HOST', 'CO_HOST', 'GUEST')),
    joined_at              TIMESTAMPTZ NOT NULL DEFAULT now(),
    left_at                TIMESTAMPTZ,
    last_connected_at      TIMESTAMPTZ,
    connection_state       TEXT,
    has_recording          BOOLEAN NOT NULL DEFAULT FALSE
);
CREATE INDEX space_participants_space_idx ON space_participants(space_id, is_active);
CREATE INDEX space_participants_user_idx ON space_participants(user_id, joined_at);
CREATE INDEX space_participants_session_idx ON space_participants(participant_session_id);

-- ── Recordings (ported from the chunked-upload pipeline) ──────────────────

CREATE TABLE recording_sessions (
    id                          TEXT PRIMARY KEY,
    source                      TEXT NOT NULL DEFAULT 'SPACE'
                                CHECK (source IN ('SPACE', 'SCREEN_RECORDER')),
    space_id                    TEXT REFERENCES spaces(id),
    user_id                     TEXT REFERENCES users(id),
    title                       TEXT,
    description                 TEXT,
    composition                 JSONB,
    outputs                     JSONB,
    uploaded                    BOOLEAN NOT NULL DEFAULT FALSE,
    space_recording_session_id  TEXT NOT NULL UNIQUE,
    share_token                 TEXT UNIQUE,
    shared_at                   TIMESTAMPTZ,
    view_count                  INT NOT NULL DEFAULT 0,
    started_at                  TIMESTAMPTZ NOT NULL DEFAULT now(),
    stopped_at                  TIMESTAMPTZ,
    status                      TEXT NOT NULL DEFAULT 'ACTIVE'
                                CHECK (status IN ('ACTIVE', 'STOPPED', 'PROCESSING', 'READY', 'FAILED')),
    egress_id                   TEXT,
    last_heartbeat_at           TIMESTAMPTZ,
    paused_at                   TIMESTAMPTZ,
    paused_ms                   BIGINT NOT NULL DEFAULT 0,
    cloud_backup                BOOLEAN NOT NULL DEFAULT FALSE,
    target_fps                  INT NOT NULL DEFAULT 30,
    video_resolution            INT NOT NULL DEFAULT 2160,
    audio_sample_rate           INT NOT NULL DEFAULT 48000,
    noise_suppression           BOOLEAN NOT NULL DEFAULT FALSE,
    auto_gain_control           BOOLEAN NOT NULL DEFAULT FALSE,
    echo_cancellation           BOOLEAN NOT NULL DEFAULT FALSE,
    recording_mode              TEXT NOT NULL DEFAULT 'VIDEO_AND_AUDIO',
    created_at                  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX recording_sessions_user_idx ON recording_sessions(user_id);
CREATE INDEX recording_sessions_space_idx ON recording_sessions(space_id);

CREATE TABLE participant_recordings (
    id                   TEXT PRIMARY KEY,
    recording_session_id TEXT NOT NULL REFERENCES recording_sessions(id) ON DELETE CASCADE,
    participant_id       TEXT REFERENCES space_participants(id),
    type                 TEXT NOT NULL CHECK (type IN ('AUDIO', 'VIDEO')),
    is_screen_share      BOOLEAN NOT NULL DEFAULT FALSE,
    container            TEXT,
    codec                TEXT,
    width                INT,
    height               INT,
    fps                  INT,
    bitrate              INT,
    sample_rate          INT,
    channels             INT,
    has_audio            BOOLEAN NOT NULL DEFAULT FALSE,
    has_video            BOOLEAN NOT NULL DEFAULT FALSE,
    video_label          TEXT,
    audio_label          TEXT,
    start_offset_ms      BIGINT,
    duration_ms          BIGINT,
    last_chunk_at        TIMESTAMPTZ,
    merged_file_key      TEXT,
    thumbnail_key        TEXT,
    file_size            BIGINT,
    checksum             TEXT,
    mime_type            TEXT,
    status               TEXT NOT NULL DEFAULT 'UPLOADING'
                         CHECK (status IN ('UPLOADING', 'UPLOADED', 'PROCESSING', 'READY', 'FAILED')),
    processing_error     TEXT,
    expected_segments    INT,
    uploaded_segments    INT NOT NULL DEFAULT 0,
    is_complete          BOOLEAN NOT NULL DEFAULT FALSE,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX participant_recordings_session_idx ON participant_recordings(recording_session_id);

CREATE TABLE recording_segments (
    id                       TEXT PRIMARY KEY,
    participant_recording_id TEXT NOT NULL REFERENCES participant_recordings(id) ON DELETE CASCADE,
    sequence_number          INT NOT NULL,
    asset_key                TEXT NOT NULL,
    start_ms                 BIGINT NOT NULL,
    duration_ms              BIGINT NOT NULL,
    size_bytes               BIGINT NOT NULL,
    checksum                 TEXT,
    sample_rate              INT,
    bit_depth                INT,
    channel_count            INT,
    status                   TEXT NOT NULL DEFAULT 'UPLOADED'
                             CHECK (status IN ('UPLOADED', 'PROCESSING', 'PROCESSED', 'FAILED')),
    uploaded_at              TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (participant_recording_id, sequence_number)
);

CREATE TABLE final_outputs (
    id                    TEXT PRIMARY KEY,
    recording_session_id  TEXT NOT NULL REFERENCES recording_sessions(id) ON DELETE CASCADE,
    space_id              TEXT REFERENCES spaces(id),
    type                  TEXT NOT NULL CHECK (type IN ('COMPOSITE', 'PER_PARTICIPANT')),
    mode                  TEXT NOT NULL DEFAULT 'MIXED' CHECK (mode IN ('MIXED', 'VIDEO_ONLY', 'AUDIO_ONLY')),
    variant               TEXT NOT NULL DEFAULT 'RAW' CHECK (variant IN ('RAW', 'ALIGNED', 'CLOUD')),
    target_participant_id TEXT,
    source_recording_id   TEXT REFERENCES participant_recordings(id),
    width INT, height INT, fps INT, bitrate INT, sample_rate INT, channels INT,
    has_audio BOOLEAN, has_video BOOLEAN,
    video_label   TEXT,
    audio_label   TEXT,
    thumbnail_key TEXT,
    master_key    TEXT,
    audio_wav_key TEXT,
    mime_type     TEXT,
    duration_ms   BIGINT,
    file_size     BIGINT,
    checksum      TEXT,
    status        TEXT NOT NULL DEFAULT 'QUEUED' CHECK (status IN ('QUEUED', 'PROCESSING', 'READY', 'FAILED')),
    error_message TEXT,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX final_outputs_session_idx ON final_outputs(recording_session_id);

CREATE TABLE recording_comments (
    id                   TEXT PRIMARY KEY,
    recording_session_id TEXT NOT NULL REFERENCES recording_sessions(id) ON DELETE CASCADE,
    user_id              TEXT REFERENCES users(id),
    author_name          TEXT NOT NULL,
    body                 TEXT NOT NULL,
    timestamp_ms         BIGINT,
    parent_id            TEXT REFERENCES recording_comments(id) ON DELETE SET NULL,
    edited_at            TIMESTAMPTZ,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX recording_comments_session_idx ON recording_comments(recording_session_id, created_at);

-- ── Background jobs (Postgres queue: no Redis needed for our own work) ────

CREATE TABLE jobs (
    id          BIGSERIAL PRIMARY KEY,
    queue       TEXT NOT NULL,
    payload     JSONB NOT NULL,
    status      TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'done', 'failed')),
    attempts    INT NOT NULL DEFAULT 0,
    max_attempts INT NOT NULL DEFAULT 5,
    run_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    locked_at   TIMESTAMPTZ,
    last_error  TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX jobs_ready_idx ON jobs(queue, run_at) WHERE status = 'queued';

-- ── Livestreaming (new in CasaTune) ───────────────────────────────────────

-- Saved destinations per user. The stream key is encrypted at rest
-- (AES-256-GCM, see src/crypto.rs) and never returned in full.
CREATE TABLE stream_destinations (
    id                TEXT PRIMARY KEY,
    user_id           TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    platform          TEXT NOT NULL CHECK (platform IN ('YOUTUBE', 'FACEBOOK', 'TWITCH', 'CUSTOM')),
    name              TEXT NOT NULL,
    ingest_url        TEXT NOT NULL,
    stream_key_enc    TEXT NOT NULL,
    stream_key_last4  TEXT NOT NULL,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX stream_destinations_user_idx ON stream_destinations(user_id);

-- One row per go-live. A space has at most one active stream at a time.
CREATE TABLE live_streams (
    id            TEXT PRIMARY KEY,
    space_id      TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    started_by    TEXT NOT NULL REFERENCES users(id),
    egress_id     TEXT UNIQUE,
    layout        TEXT NOT NULL DEFAULT 'speaker',
    status        TEXT NOT NULL DEFAULT 'STARTING'
                  CHECK (status IN ('STARTING', 'LIVE', 'ENDING', 'ENDED', 'FAILED')),
    error         TEXT,
    started_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    ended_at      TIMESTAMPTZ
);
CREATE UNIQUE INDEX live_streams_one_active_per_space
    ON live_streams(space_id) WHERE status IN ('STARTING', 'LIVE', 'ENDING');

-- Which destinations a stream is pushing to (destinations can be added or
-- dropped mid-stream).
CREATE TABLE live_stream_targets (
    live_stream_id TEXT NOT NULL REFERENCES live_streams(id) ON DELETE CASCADE,
    destination_id TEXT NOT NULL REFERENCES stream_destinations(id) ON DELETE CASCADE,
    status         TEXT NOT NULL DEFAULT 'ACTIVE' CHECK (status IN ('ACTIVE', 'REMOVED', 'FAILED')),
    error          TEXT,
    added_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    removed_at     TIMESTAMPTZ,
    PRIMARY KEY (live_stream_id, destination_id)
);
